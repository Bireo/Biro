"""Offline enhancement-template tests; no VapourSynth, GPU models, or private media loaded."""
import ast
import json
import os
import pathlib
import tempfile
import unittest
from fractions import Fraction

ROOT = pathlib.Path(__file__).resolve().parents[1]
V = ROOT / "crates/cinema-server/src/vpy"


def generated(name, **substitutions):
    s = (V / name).read_text(encoding="utf8")
    for k, value in substitutions.items():
        s = s.replace(k, value)
    return s


class Templates(unittest.TestCase):
    def setUp(self):
        self.pack = json.dumps('D:/视频/quoted" folder', ensure_ascii=False)
        self.rife = generated("rife_60fps.vpy", __PACK_DIR_JSON__=self.pack)
        self.sr = generated("l4_sr.vpy", __PACK_DIR_JSON__=self.pack,
                            __MODEL_FILENAME_JSON__=json.dumps("fixture.onnx"),
                            __LABEL__="fixture")

    def test_python_syntax_and_distinct_model_inputs(self):
        ast.parse(self.rife)
        for model in ("span_x2_fp16.onnx", "real_esrgan_x2.onnx", "animejanai_x2.onnx"):
            ast.parse(generated("l4_sr.vpy", __PACK_DIR_JSON__=self.pack,
                      __MODEL_FILENAME_JSON__=json.dumps(model), __LABEL__=model))
        self.assertIn("ratio = Fraction(_TARGET_FPS, 1) / src_fps_exact", self.rife)
        self.assertEqual(Fraction(60, 1) / Fraction(24000, 1001), Fraction(1001, 400))
        self.assertIn("does not support exact fractional cadence", self.rife)
        self.assertNotIn("clip.resize.Spline36(nw, 1080)", self.rife)
        self.assertNotIn("_is_fp16_onnx", self.sr)

    def test_metadata_protobuf_real_input_dtype_not_filename(self):
        # Execute only metadata reader declarations, never model inference/runtime imports.
        names = {"_varint", "_proto_fields", "_field", "_model_input_dtype"}
        tree = ast.parse(self.sr)
        functions = ast.Module(body=[n for n in tree.body if isinstance(n, ast.FunctionDef) and n.name in names], type_ignores=[])
        env = {"os": os}
        exec(compile(functions, "metadata-fixture", "exec"), env)
        inspect_dtype = env["_model_input_dtype"]

        def varint(n):
            out = bytearray()
            while n >= 128:
                out.append((n & 127) | 128)
                n >>= 7
            out.append(n)
            return bytes(out)

        def value(field, n):
            return varint(field << 3) + varint(n)

        def blob(field, data):
            return varint((field << 3) | 2) + varint(len(data)) + data

        def model(dtype):
            image = blob(1, b"image") + blob(2, blob(1, value(1, dtype)))
            const = blob(1, b"const") + blob(2, blob(1, value(1, 10)))
            graph = blob(5, blob(8, b"const")) + blob(11, const) + blob(11, image)
            return blob(7, graph)

        # Caller controls validation storage. Use the specified E: directory (or
        # caller-selected TMPDIR outside the repository for other environments).
        test_root = pathlib.Path(os.environ["BIRO_TEST_TEMP"])
        test_root.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="vpy-", dir=test_root) as folder:
            fixture = pathlib.Path(folder) / "definitely_fp16.onnx"
            fixture.write_bytes(model(1))
            self.assertEqual(inspect_dtype(str(fixture)), 1)
            fixture.write_bytes(model(10))
            self.assertEqual(inspect_dtype(str(fixture)), 10)
            fixture.write_bytes(model(7))
            with self.assertRaises(ValueError):
                inspect_dtype(str(fixture))
            fixture.write_bytes(b"\x3a\x7f")
            with self.assertRaises(ValueError):
                inspect_dtype(str(fixture))


if __name__ == "__main__":
    unittest.main()
