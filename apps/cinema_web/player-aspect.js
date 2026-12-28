/** Display geometry shared by the enhanced compositor and view overlays.
 *  Coordinates are viewport-local CSS pixels; cover imageRect may start negative.
 *  UVs are normalized top-left source coordinates, never an oversized framebuffer. */
export function normalizeAspectMode(mode) {
  return mode === 'cover' || mode === 'fill' ? mode : 'contain';
}
export function getAspectGeometry(sourceWidth, sourceHeight, viewWidth, viewHeight, mode = 'contain') {
  const requested = normalizeAspectMode(mode);
  const sw = Number(sourceWidth), sh = Number(sourceHeight), vw = Number(viewWidth), vh = Number(viewHeight);
  if (![sw, sh, vw, vh].every(n => Number.isFinite(n) && n > 0)) {
    const rect = { x: 0, y: 0, w: Math.max(0, Number.isFinite(vw) ? vw : 0), h: Math.max(0, Number.isFinite(vh) ? vh : 0) };
    return { mode: requested, imageRect: rect, viewport: rect, uv: [0, 0, 1, 1], valid: false };
  }
  if (requested === 'fill') {
    const rect = { x: 0, y: 0, w: vw, h: vh };
    return { mode: requested, imageRect: rect, viewport: rect, uv: [0, 0, 1, 1], valid: true };
  }
  const sx = vw / sw, sy = vh / sh;
  const scale = requested === 'cover' ? Math.max(sx, sy) : Math.min(sx, sy);
  const w = sw * scale, h = sh * scale;
  const x = (vw - w) * 0.5, y = (vh - h) * 0.5;
  const imageRect = { x, y, w, h };
  if (requested === 'contain') return { mode: requested, imageRect, viewport: imageRect, uv: [0, 0, 1, 1], valid: true };
  const u = Math.min(1, vw / w), v = Math.min(1, vh / h);
  return { mode: requested, imageRect, viewport: { x: 0, y: 0, w: vw, h: vh }, uv: [(1-u)*0.5, (1-v)*0.5, u, v], valid: true };
}
