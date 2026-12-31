/**
 * Zero-dependency WebCodecs decode engine (hardware preference, actual implementation undisclosed) + Incremental fMP4 (ISO-BMFF) Demuxer.
 * Inspired by mediabunny & libmedia architectures for low-memory 4K GPU decoding in browsers.
 */

const MAX_FRAME_QUEUE = 8;
const MAX_FMP4_BUFFER_BYTES = 64 * 1024 * 1024;
const MAX_NON_FRAG_PROBE_BYTES = 2 * 1024 * 1024; // 2 MiB guard for non-fragmented MP4
const AAC_SAMPLE_RATES = [
  96000, 88200, 64000, 48000, 44100, 32000,
  24000, 22050, 16000, 12000, 11025, 8000, 7350,
];

function hex2(n) {
  return (n & 0xff).toString(16).toUpperCase().padStart(2, '0');
}

function pad2(n) {
  return String(n).padStart(2, '0');
}

function readFourCC(view, offset) {
  return String.fromCharCode(
    view.getUint8(offset),
    view.getUint8(offset + 1),
    view.getUint8(offset + 2),
    view.getUint8(offset + 3),
  );
}

function readUint64(view, offset) {
  const hi = view.getUint32(offset);
  const lo = view.getUint32(offset + 4);
  return hi * 4294967296 + lo;
}

function reverseBits32(val) {
  let out = 0;
  for (let i = 0; i < 32; i++) {
    out = (out << 1) | ((val >>> i) & 1);
  }
  return out >>> 0;
}

function buildHevcCodecString(fourcc, desc) {
  if (!desc || desc.byteLength < 13) return `${fourcc}.1.6.L150.B0`;
  const b1 = desc[1];
  const profileSpace = ['', 'A', 'B', 'C'][(b1 >> 6) & 0x03];
  const tierChar = (b1 >> 5) & 0x01 ? 'H' : 'L';
  const profileIdc = b1 & 0x1f;
  const compatRaw =
    ((desc[2] << 24) | (desc[3] << 16) | (desc[4] << 8) | desc[5]) >>> 0;
  const compatHex = reverseBits32(compatRaw).toString(16).toUpperCase();
  const levelIdc = desc[12];
  let lastNonZero = 11;
  while (lastNonZero > 6 && desc[lastNonZero] === 0) lastNonZero--;
  const constraints = [];
  for (let i = 6; i <= lastNonZero; i++) {
    constraints.push(desc[i].toString(16).toUpperCase());
  }
  return `${fourcc}.${profileSpace}${profileIdc}.${compatHex}.${tierChar}${levelIdc}.${constraints.join('.')}`;
}

function buildAvcCodecString(fourcc, desc) {
  if (!desc || desc.byteLength < 4) return `${fourcc}.640028`;
  return `${fourcc}.${hex2(desc[1])}${hex2(desc[2])}${hex2(desc[3])}`;
}

function buildAv1CodecString(desc) {
  if (!desc || desc.byteLength < 4) return 'av01.0.08M.08';
  const b1 = desc[1];
  const b2 = desc[2];
  const profile = (b1 >> 5) & 0x07;
  const level = b1 & 0x1f;
  const tier = (b2 >> 7) & 0x01 ? 'H' : 'M';
  const highBit = (b2 >> 6) & 0x01;
  const twelveBit = (b2 >> 5) & 0x01;
  const bitDepth = highBit ? (twelveBit ? 12 : 10) : 8;
  return `av01.${profile}.${pad2(level)}${tier}.${pad2(bitDepth)}`;
}

function buildVp9CodecString(desc) {
  // vpcC is a FullBox: 4 bytes version/flags + profile, level, bitDepth/chroma/range
  if (!desc || desc.byteLength < 7) return 'vp09.00.41.08';
  const profile = desc[4];
  const level = desc[5];
  const bitDepth = (desc[6] >> 4) & 0x0f;
  return `vp09.${pad2(profile)}.${pad2(level)}.${pad2(bitDepth || 8)}`;
}

function parseEsdsDescriptor(bytes) {
  // Skip 4-byte FullBox version + flags
  let pos = 4;
  const len = bytes.byteLength;
  const readDescLen = () => {
    let size = 0;
    let byte = 0;
    let count = 0;
    do {
      if (pos >= len) return 0;
      byte = bytes[pos++];
      size = (size << 7) | (byte & 0x7f);
      count++;
    } while ((byte & 0x80) !== 0 && count < 4);
    return size;
  };

  let objectTypeIndication = 0x40;
  let asc = null;

  while (pos < len) {
    const tag = bytes[pos++];
    const descLen = readDescLen();
    const end = Math.min(len, pos + descLen);
    if (tag === 0x03) {
      // ES_DescrTag: 2B ES_ID + 1B flags
      if (pos + 3 > end) break;
      const flags = bytes[pos + 2];
      pos += 3;
      if (flags & 0x80) pos += 2; // streamDependenceFlag
      if (flags & 0x40 && pos < end) pos += 1 + bytes[pos]; // URL_Flag
      if (flags & 0x20) pos += 2; // OCRstreamFlag
      continue;
    }
    if (tag === 0x04) {
      // DecoderConfigDescrTag: 1B objectTypeIndication + 12B metadata
      if (pos + 13 > end) break;
      objectTypeIndication = bytes[pos];
      pos += 13;
      continue;
    }
    if (tag === 0x05) {
      // DecoderSpecificInfoTag (AudioSpecificConfig)
      asc = bytes.slice(pos, end);
      break;
    }
    pos = end;
  }

  let codec = 'mp4a.40.2';
  let sampleRate = 0;
  let numberOfChannels = 0;
  if (asc && asc.byteLength >= 2) {
    let aot = (asc[0] >> 3) & 0x1f;
    const freqIdx = ((asc[0] & 0x07) << 1) | ((asc[1] >> 7) & 0x01);
    if (freqIdx < AAC_SAMPLE_RATES.length) {
      sampleRate = AAC_SAMPLE_RATES[freqIdx];
    }
    numberOfChannels = (asc[1] >> 3) & 0x0f;
    if (aot === 0) aot = 2;
    codec = `mp4a.${objectTypeIndication.toString(16)}.${aot}`;
  } else if (objectTypeIndication !== 0x40) {
    codec = `mp4a.${objectTypeIndication.toString(16)}`;
  }
  return { codec, description: asc, sampleRate, numberOfChannels };
}

function iterateBoxes(bytes, start, end, onBox) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let pos = start;
  while (pos + 8 <= end) {
    let size = view.getUint32(pos);
    const type = readFourCC(view, pos + 4);
    let headerSize = 8;
    if (size === 1) {
      if (pos + 16 > end) break;
      size = readUint64(view, pos + 8);
      headerSize = 16;
    } else if (size === 0) {
      size = end - pos;
    }
    if (size < headerSize || pos + size > end) break;
    onBox(type, pos + headerSize, pos + size, pos, headerSize);
    pos += size;
  }
}

/**
 * Probe 3840x2160 configuration support, not actual hardware decoding.
 */
export async function probeWebCodecs4kSupport() {
  const empty = { supported: false, hardware: null, hardwarePreferenceAccepted: false, evidence: "configuration-support-only" };
  const available =
    typeof VideoDecoder === 'function' &&
    typeof VideoDecoder.isConfigSupported === 'function';
  if (!available) {
    return {
      available: false,
      h264_4k: { ...empty },
      hevc_4k: { ...empty },
      av1_4k: { ...empty },
      vp9_4k: { ...empty },
    };
  }

  const probeCodecList = async (codecs) => {
    for (const codec of codecs) {
      try {
        const hw = await VideoDecoder.isConfigSupported({
          codec,
          codedWidth: 3840,
          codedHeight: 2160,
          hardwareAcceleration: 'prefer-hardware',
        });
        if (hw?.supported) {
          // WebCodecs hardwareAcceleration is a preference, not decoder implementation readback.
          return { supported: true, hardware: null, hardwarePreferenceAccepted: true, evidence: 'configuration-support-only', codec, codedWidth:3840, codedHeight:2160 };
        }
      } catch {
        // try next profile
      }
    }
    for (const codec of codecs) {
      try {
        const sw = await VideoDecoder.isConfigSupported({
          codec,
          codedWidth: 3840,
          codedHeight: 2160,
          hardwareAcceleration: 'no-preference',
        });
        if (sw?.supported) {
          return { supported: true, hardware: null, hardwarePreferenceAccepted: false, evidence: 'configuration-support-only', codec, codedWidth:3840, codedHeight:2160 };
        }
      } catch {
        // try next profile
      }
    }
    return { ...empty };
  };

  const [h264_4k, hevc_4k, av1_4k, vp9_4k] = await Promise.all([
    probeCodecList(['avc1.640033', 'avc1.640028']),
    probeCodecList(['hvc1.2.4.L153.B0', 'hev1.2.4.L153.B0', 'hvc1.1.6.L150.B0']),
    probeCodecList(['av01.0.12M.10', 'av01.0.08M.08']),
    probeCodecList(['vp09.02.51.10']),
  ]);

  return { available: true, h264_4k, hevc_4k, av1_4k, vp9_4k };
}

/**
 * Incremental ISO-BMFF (fMP4) demuxer supporting arbitrarily chunked byte streams.
 */
export class Fmp4Demuxer {
  constructor({ onMoov, onSamples, onError } = {}) {
    this._onMoov = onMoov;
    this._onSamples = onSamples;
    this._onError = onError;
    this._buf = new Uint8Array(0);
    this._streamOffset = 0;
    this._bytesReceived = 0;
    this._failed = false;

    this.hasMoov = false;
    this.hasMoof = false;
    this.durationSec = NaN;
    this.tracks = new Map();
    this.trex = new Map();
    this._trackDecodeTime = new Map();
    this._pendingMoof = null;
  }

  append(chunk) {
    if (this._failed || !chunk || chunk.byteLength === 0) return;
    const incoming = chunk instanceof Uint8Array ? chunk : new Uint8Array(chunk);
    if (this._buf.byteLength + incoming.byteLength > MAX_FMP4_BUFFER_BYTES) {
      this._fail(new Error('fMP4 parser input exceeds bounded buffer'));
      return;
    }
    this._bytesReceived += incoming.byteLength;

    if (this._buf.byteLength === 0) {
      this._buf = incoming;
    } else {
      const merged = new Uint8Array(this._buf.byteLength + incoming.byteLength);
      merged.set(this._buf, 0);
      merged.set(incoming, this._buf.byteLength);
      this._buf = merged;
    }

    this._consumeBoxes();

    if (!this._failed && !this.hasMoof && this._bytesReceived > MAX_NON_FRAG_PROBE_BYTES) {
      this._fail(new Error('Non-fragmented MP4 stream: no moof box found within first 2 MiB'));
    }
  }

  _fail(err) {
    if (this._failed) return;
    this._failed = true;
    this._buf = new Uint8Array(0);
    this._onError?.(err);
  }

  _consumeBoxes() {
    let offset = 0;
    const total = this._buf.byteLength;
    const view = new DataView(this._buf.buffer, this._buf.byteOffset, total);

    while (offset + 8 <= total && !this._failed) {
      let size = view.getUint32(offset);
      const type = readFourCC(view, offset + 4);
      let headerSize = 8;
      if (size === 1) {
        if (offset + 16 > total) break;
        size = readUint64(view, offset + 8);
        headerSize = 16;
      } else if (size === 0) {
        // Box extends to EOF; cannot know length while streaming
        break;
      }

      if (size < headerSize) {
        this._fail(new Error(`Malformed MP4 box "${type}" with invalid size ${size}`));
        return;
      }

      // Fail fast on non-fragmented MP4 with giant mdat before any moof
      if (type === 'mdat' && !this.hasMoof) {
        this._fail(new Error('Non-fragmented MP4 stream: mdat encountered before moof'));
        return;
      }

      if (offset + size > total) {
        // Wait for more bytes unless we already blew past non-fragmented threshold
        if (!this.hasMoof && size > MAX_NON_FRAG_PROBE_BYTES && type !== 'moov') {
          this._fail(new Error(`Non-fragmented MP4 stream: oversized "${type}" box before moof`));
          return;
        }
        break;
      }

      const boxFileOffset = this._streamOffset + offset;
      const payloadStart = offset + headerSize;
      const payloadEnd = offset + size;

      if (type === 'moov') {
        this._parseMoov(this._buf, payloadStart, payloadEnd);
      } else if (type === 'moof') {
        this.hasMoof = true;
        this._pendingMoof = this._parseMoof(this._buf, payloadStart, payloadEnd, boxFileOffset);
      } else if (type === 'mdat') {
        if (this._pendingMoof) {
          this._extractMdatSamples(
            this._pendingMoof,
            this._buf.subarray(payloadStart, payloadEnd),
            boxFileOffset + headerSize,
          );
          this._pendingMoof = null;
        }
      }

      offset += size;
    }

    if (offset > 0) {
      this._streamOffset += offset;
      this._buf = offset < total ? this._buf.slice(offset) : new Uint8Array(0);
    }
  }

  _parseMoov(bytes, start, end) {
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    let movieTimescale = 1000;
    let movieDuration = 0;

    iterateBoxes(bytes, start, end, (type, pStart, pEnd) => {
      if (type === 'mvhd') {
        const version = bytes[pStart];
        if (version === 1 && pStart + 32 <= pEnd) {
          movieTimescale = view.getUint32(pStart + 20) || 1000;
          const dur = readUint64(view, pStart + 24);
          if (dur > 0 && dur < Number.MAX_SAFE_INTEGER) movieDuration = dur;
        } else if (pStart + 20 <= pEnd) {
          movieTimescale = view.getUint32(pStart + 12) || 1000;
          const dur = view.getUint32(pStart + 16);
          if (dur > 0 && dur !== 0xffffffff) movieDuration = dur;
        }
      } else if (type === 'mvex') {
        iterateBoxes(bytes, pStart, pEnd, (cType, cStart, cEnd) => {
          if (cType === 'trex' && cStart + 24 <= cEnd) {
            const trackId = view.getUint32(cStart + 4);
            this.trex.set(trackId, {
              trackId,
              defaultSampleDescriptionIndex: view.getUint32(cStart + 8),
              defaultSampleDuration: view.getUint32(cStart + 12),
              defaultSampleSize: view.getUint32(cStart + 16),
              defaultSampleFlags: view.getUint32(cStart + 20),
            });
          }
        });
      } else if (type === 'trak') {
        const track = this._parseTrak(bytes, view, pStart, pEnd);
        if (track && track.id > 0) {
          this.tracks.set(track.id, track);
        }
      }
    });

    if (movieDuration > 0 && movieTimescale > 0) {
      this.durationSec = movieDuration / movieTimescale;
    } else {
      for (const track of this.tracks.values()) {
        if (track.durationSec > 0 && Number.isFinite(track.durationSec)) {
          this.durationSec = Math.max(this.durationSec || 0, track.durationSec);
        }
      }
    }

    this.hasMoov = true;
    let videoTrack = null;
    let audioTrack = null;
    for (const track of this.tracks.values()) {
      if (track.type === 'video' && !videoTrack) videoTrack = track;
      else if (track.type === 'audio' && !audioTrack) audioTrack = track;
    }
    this._onMoov?.({
      durationSec: this.durationSec,
      videoTrack,
      audioTrack,
      tracks: this.tracks,
    });
  }

  _parseTrak(bytes, view, start, end) {
    const track = {
      id: 0,
      type: 'other',
      timescale: 90000,
      durationSec: NaN,
      codec: '',
      width: 0,
      height: 0,
      sampleRate: 0,
      numberOfChannels: 0,
      description: null,
    };

    iterateBoxes(bytes, start, end, (type, pStart, pEnd) => {
      if (type === 'tkhd') {
        const version = bytes[pStart];
        if (version === 1 && pStart + 24 <= pEnd) {
          track.id = view.getUint32(pStart + 20);
        } else if (pStart + 16 <= pEnd) {
          track.id = view.getUint32(pStart + 12);
        }
        if (pEnd - pStart >= 8) {
          const w = view.getUint32(pEnd - 8) >>> 16;
          const h = view.getUint32(pEnd - 4) >>> 16;
          if (w > 0 && !track.width) track.width = w;
          if (h > 0 && !track.height) track.height = h;
        }
      } else if (type === 'mdia') {
        this._parseMdia(bytes, view, pStart, pEnd, track);
      }
    });

    return track;
  }

  _parseMdia(bytes, view, start, end, track) {
    iterateBoxes(bytes, start, end, (type, pStart, pEnd) => {
      if (type === 'mdhd') {
        const version = bytes[pStart];
        if (version === 1 && pStart + 32 <= pEnd) {
          track.timescale = view.getUint32(pStart + 20) || 90000;
          const dur = readUint64(view, pStart + 24);
          if (dur > 0 && dur < Number.MAX_SAFE_INTEGER) track.durationSec = dur / track.timescale;
        } else if (pStart + 20 <= pEnd) {
          track.timescale = view.getUint32(pStart + 12) || 90000;
          const dur = view.getUint32(pStart + 16);
          if (dur > 0 && dur !== 0xffffffff) track.durationSec = dur / track.timescale;
        }
      } else if (type === 'hdlr' && pStart + 12 <= pEnd) {
        const handler = readFourCC(view, pStart + 8);
        if (handler === 'vide') track.type = 'video';
        else if (handler === 'soun') track.type = 'audio';
      } else if (type === 'minf') {
        iterateBoxes(bytes, pStart, pEnd, (mType, mStart, mEnd) => {
          if (mType === 'stbl') {
            iterateBoxes(bytes, mStart, mEnd, (sType, sStart, sEnd) => {
              if (sType === 'stsd') {
                this._parseStsd(bytes, view, sStart, sEnd, track);
              }
            });
          }
        });
      }
    });
  }

  _parseStsd(bytes, view, start, end, track) {
    if (start + 8 > end) return;
    // Skip 4B FullBox header + 4B entryCount
    let parsed = false;
    iterateBoxes(bytes, start + 8, end, (entryType, eStart, eEnd) => {
      if (parsed) return;
      if (
        entryType === 'avc1' ||
        entryType === 'avc3' ||
        entryType === 'hvc1' ||
        entryType === 'hev1' ||
        entryType === 'av01' ||
        entryType === 'vp09' ||
        entryType === 'vp08'
      ) {
        parsed = true;
        track.type = 'video';
        if (eStart + 28 <= eEnd) {
          const w = view.getUint16(eStart + 24);
          const h = view.getUint16(eStart + 26);
          if (w > 0) track.width = w;
          if (h > 0) track.height = h;
        }
        const subStart = eStart + 78;
        if (subStart < eEnd) {
          iterateBoxes(bytes, subStart, eEnd, (cType, cStart, cEnd) => {
            const payload = bytes.slice(cStart, cEnd);
            if (cType === 'avcC') {
              track.description = payload;
              track.codec = buildAvcCodecString(entryType, payload);
            } else if (cType === 'hvcC') {
              track.description = payload;
              track.codec = buildHevcCodecString(entryType, payload);
            } else if (cType === 'av1C') {
              track.description = payload;
              track.codec = buildAv1CodecString(payload);
            } else if (cType === 'vpcC') {
              track.description = payload;
              track.codec = buildVp9CodecString(payload);
            }
          });
        }
        if (!track.codec) track.codec = entryType;
      } else if (entryType === 'mp4a' || entryType === 'Opus' || entryType === 'opus') {
        parsed = true;
        track.type = 'audio';
        let subOffset = 28;
        if (eStart + 28 <= eEnd) {
          const audioVer = view.getUint16(eStart + 8);
          track.numberOfChannels = view.getUint16(eStart + 16) || 2;
          track.sampleRate = (view.getUint32(eStart + 24) >>> 16) || 48000;
          if (audioVer === 1) subOffset = 44;
          else if (audioVer === 2) subOffset = 64;
        }
        if (entryType === 'Opus' || entryType === 'opus') {
          track.codec = 'opus';
        } else {
          track.codec = 'mp4a.40.2';
        }
        const subStart = eStart + subOffset;
        if (subStart < eEnd) {
          iterateBoxes(bytes, subStart, eEnd, (cType, cStart, cEnd) => {
            if (cType === 'esds') {
              const info = parseEsdsDescriptor(bytes.subarray(cStart, cEnd));
              track.codec = info.codec;
              if (info.description) track.description = info.description;
              if (info.sampleRate > 0) track.sampleRate = info.sampleRate;
              if (info.numberOfChannels > 0) track.numberOfChannels = info.numberOfChannels;
            } else if (cType === 'dOps') {
              track.description = bytes.slice(cStart, cEnd);
            }
          });
        }
      }
    });
  }

  _parseMoof(bytes, start, end, moofFileOffset) {
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    const moof = { fileOffset: moofFileOffset, sequenceNumber: 0, trafs: [] };

    iterateBoxes(bytes, start, end, (type, pStart, pEnd) => {
      if (type === 'mfhd' && pStart + 8 <= pEnd) {
        moof.sequenceNumber = view.getUint32(pStart + 4);
      } else if (type === 'traf') {
        const traf = this._parseTraf(bytes, view, pStart, pEnd);
        if (traf.trackId > 0) moof.trafs.push(traf);
      }
    });

    return moof;
  }

  _parseTraf(bytes, view, start, end) {
    const traf = {
      trackId: 0,
      baseDataOffset: null,
      defaultBaseIsMoof: false,
      defaultSampleDuration: null,
      defaultSampleSize: null,
      defaultSampleFlags: null,
      baseMediaDecodeTime: null,
      truns: [],
    };

    iterateBoxes(bytes, start, end, (type, pStart, pEnd) => {
      if (type === 'tfhd' && pStart + 8 <= pEnd) {
        const flags =
          (bytes[pStart + 1] << 16) | (bytes[pStart + 2] << 8) | bytes[pStart + 3];
        traf.trackId = view.getUint32(pStart + 4);
        let pos = pStart + 8;
        if (flags & 0x000001 && pos + 8 <= pEnd) {
          traf.baseDataOffset = readUint64(view, pos);
          pos += 8;
        }
        if (flags & 0x000002 && pos + 4 <= pEnd) pos += 4; // sample_description_index
        if (flags & 0x000008 && pos + 4 <= pEnd) {
          traf.defaultSampleDuration = view.getUint32(pos);
          pos += 4;
        }
        if (flags & 0x000010 && pos + 4 <= pEnd) {
          traf.defaultSampleSize = view.getUint32(pos);
          pos += 4;
        }
        if (flags & 0x000020 && pos + 4 <= pEnd) {
          traf.defaultSampleFlags = view.getUint32(pos);
        }
        traf.defaultBaseIsMoof = Boolean(flags & 0x020000);
      } else if (type === 'tfdt' && pStart + 8 <= pEnd) {
        const version = bytes[pStart];
        if (version === 1 && pStart + 12 <= pEnd) {
          traf.baseMediaDecodeTime = readUint64(view, pStart + 4);
        } else {
          traf.baseMediaDecodeTime = view.getUint32(pStart + 4);
        }
      } else if (type === 'trun' && pStart + 8 <= pEnd) {
        const version = bytes[pStart];
        const flags =
          (bytes[pStart + 1] << 16) | (bytes[pStart + 2] << 8) | bytes[pStart + 3];
        const sampleCount = view.getUint32(pStart + 4);
        if (sampleCount > 100_000) { this._fail(new Error('Fragment sample count exceeds safety limit')); return; }
        let pos = pStart + 8;
        let dataOffset = null;
        let firstSampleFlags = null;

        if (flags & 0x000001 && pos + 4 <= pEnd) {
          dataOffset = view.getInt32(pos);
          pos += 4;
        }
        if (flags & 0x000004 && pos + 4 <= pEnd) {
          firstSampleFlags = view.getUint32(pos);
          pos += 4;
        }

        const hasDuration = Boolean(flags & 0x000100);
        const hasSize = Boolean(flags & 0x000200);
        const hasFlags = Boolean(flags & 0x000400);
        const hasCts = Boolean(flags & 0x000800);
        const entries = [];

        for (let i = 0; i < sampleCount; i++) {
          let duration = null;
          let size = null;
          let sampleFlags = null;
          let cts = 0;
          if (hasDuration && pos + 4 <= pEnd) {
            duration = view.getUint32(pos);
            pos += 4;
          }
          if (hasSize && pos + 4 <= pEnd) {
            size = view.getUint32(pos);
            pos += 4;
          }
          if (hasFlags && pos + 4 <= pEnd) {
            sampleFlags = view.getUint32(pos);
            pos += 4;
          }
          if (hasCts && pos + 4 <= pEnd) {
            cts = version === 0 ? view.getUint32(pos) : view.getInt32(pos);
            pos += 4;
          }
          entries.push({ duration, size, sampleFlags, cts });
        }

        traf.truns.push({ dataOffset, firstSampleFlags, entries });
      }
    });

    return traf;
  }

  _extractMdatSamples(moof, mdatPayload, mdatPayloadFileOffset) {
    const samples = [];
    let sequentialCursor = 0;

    for (const traf of moof.trafs) {
      const track = this.tracks.get(traf.trackId);
      if (!track || (track.type !== 'video' && track.type !== 'audio')) continue;
      const trex = this.trex.get(traf.trackId);
      const timescale = track.timescale || 90000;

      const defaultDuration =
        traf.defaultSampleDuration ?? trex?.defaultSampleDuration ?? 0;
      const defaultSize =
        traf.defaultSampleSize ?? trex?.defaultSampleSize ?? 0;
      const defaultFlags =
        traf.defaultSampleFlags ?? trex?.defaultSampleFlags ?? null;

      let decodeTime =
        traf.baseMediaDecodeTime != null
          ? traf.baseMediaDecodeTime
          : this._trackDecodeTime.get(traf.trackId) || 0;

      const baseOffset =
        traf.baseDataOffset != null ? traf.baseDataOffset : moof.fileOffset;

      for (const trun of traf.truns) {
        let cursor =
          trun.dataOffset != null
            ? baseOffset + trun.dataOffset - mdatPayloadFileOffset
            : sequentialCursor;

        for (let i = 0; i < trun.entries.length; i++) {
          const entry = trun.entries[i];
          const duration = entry.duration ?? defaultDuration;
          const size = entry.size ?? defaultSize;
          const flags =
            entry.sampleFlags ??
            (i === 0 && trun.firstSampleFlags != null
              ? trun.firstSampleFlags
              : defaultFlags);

          let isKey = track.type === 'audio';
          if (track.type === 'video') {
            if (flags != null) {
              const dependsOn = (flags >>> 24) & 0x03;
              const isNonSync = ((flags >>> 16) & 0x01) === 1;
              isKey = dependsOn === 2 ? true : !isNonSync;
            } else {
              isKey = i === 0;
            }
          }

          if (size > 0 && cursor >= 0 && cursor + size <= mdatPayload.byteLength) {
            const dtsUs = Math.round((decodeTime / timescale) * 1e6);
            const ptsUs = Math.round(((decodeTime + entry.cts) / timescale) * 1e6);
            const durationUs = Math.round((duration / timescale) * 1e6);
            samples.push({
              trackType: track.type,
              trackId: traf.trackId,
              dtsUs,
              ptsUs,
              durationUs,
              isKey,
              data: mdatPayload.slice(cursor, cursor + size),
            });
          }

          cursor += size;
          decodeTime += duration;
        }
        sequentialCursor = Math.max(sequentialCursor, cursor);
      }

      this._trackDecodeTime.set(traf.trackId, decodeTime);
    }

    if (samples.length > 0) {
      this._onSamples?.(samples);
    }
  }
}

function buildSeekUrl(baseUrl, startSec) {
  const isRemux = /\/remux(?:\?|#|$)/i.test(String(baseUrl || ''));
  if (!isRemux) return { url: baseUrl, serverSeek: false };
  try {
    const isAbs = /^https?:\/\//i.test(baseUrl);
    const u = new URL(baseUrl, isAbs ? undefined : 'http://local.invalid');
    if (Number.isFinite(startSec) && startSec > 0.5) {
      u.searchParams.set('start', startSec.toFixed(1));
    } else {
      u.searchParams.delete('start');
    }
    return {
      url: isAbs ? u.toString() : `${u.pathname}${u.search}${u.hash}`,
      serverSeek: true,
    };
  } catch {
    return { url: baseUrl, serverSeek: false };
  }
}

/**
 * Production WebCodecs player; requested hardware preference is not actual implementation.
 */
export class WebCodecsPlayer {
  constructor({ canvas = null, onTimeUpdate = null, onDurationChange = null,
    onStateChange = null, onError = null, onReady = null } = {}) {
    this._canvas = canvas;
    this._ctx = canvas?.getContext('2d', { alpha: false, desynchronized: true }) || null;
    Object.assign(this, { _onTimeUpdate: onTimeUpdate, _onDurationChange: onDurationChange,
      _onStateChange: onStateChange, _onError: onError, _onReady: onReady });
    this._destroyed = false;
    this._active = false;
    this._playing = false;
    this._ended = false;
    this._url = '';
    this._startSec = 0;
    this._playbackRate = 1;
    this._volume = 1;
    this._muted = false;
    this._loadGen = 0;
    this._ready = null;
    this._startTimer = null;
    this._rafId = 0;
    this._videoQueue = [];
    this._pendingAudio = [];
    this._audioNodes = new Set();
    this._bpResolvers = [];
    this._duration = NaN;
    this._currentTime = 0;
    this._clockRunning = false;
    this._clockAnchorMediaSec = 0;
    this._clockAnchorPerfMs = 0;
    this._audioAnchorCtxTime = null;
    this._audioAnchorMediaSec = null;
    this._nextAudioCtxTime = 0;
    this._audioExhausted = false;
    this._hasAudio = false;
    this._decoderFrameInfo=null;this._decoderPreference=null;this._audioCodec=null;
  }

  // Resolves at the first presented frame, not at network EOF. The pump lives
  // independently and is cancelled by seek/close/new generation.
  async load(url, { startSec = 0, autoplay = true, playbackRate = 1, targetSec = null } = {}) {
    if (this._destroyed) return false;
    this._cleanupPipeline();
    const gen = ++this._loadGen;
    this._url = String(url || '');
    this._startSec = Math.max(0, Number(startSec) || 0);
    this._targetSec = targetSec == null ? this._startSec : Math.max(0, Number(targetSec) || 0);
    this._playbackRate = Math.max(0.25, Math.min(4, Number(playbackRate) || 1));
    this._active = true;
    this._playing = Boolean(autoplay);
    this._ended = false;
    this._inputEof = false;
    this._readyEmitted = false;
    this._posterDrawn = false;
    this._gotFirstVideoKey = false;
    this._ptsBaseOffsetSec = 0;
    this._duration = NaN;
    this._currentTime = this._targetSec;
    this._decodedFrames = 0;
    this._codec=null;this._width=0;this._height=0;this._decoderFrameInfo=null;this._decoderPreference=null;this._audioCodec=null;
    this._presentedFrames = 0;
    this._droppedFrames = 0;
    this._discardedPreroll = 0;
    this._stallCount = 0;
    this._buffering = false;
    this._fps = 0;
    this._fpsWindowFrames = 0;
    this._fpsWindowStartMs = performance.now();
    this._lastTimeEmitMs = -Infinity;
    this._lastVideoEndSec = 0;
    this._hasAudio = false;
    this._audioExhausted = false;
    this._anchorClock(this._targetSec);
    const promise = new Promise(resolve => { this._ready = { gen, resolve }; });
    this._startTimer = setTimeout(() => this._fail(new Error('WebCodecs first frame timed out'), gen), 18000);
    this._startTimer?.unref?.();
    this._emitState('loading');
    if (typeof VideoDecoder !== 'function' || typeof EncodedVideoChunk !== 'function') {
      this._fail(new Error('WebCodecs VideoDecoder is not supported in this browser'), gen);
      return promise;
    }
    const ctrl = new AbortController();
    this._abortCtrl = ctrl;
    this._consumeStream(gen, ctrl).catch(err => {
      if (err?.name !== 'AbortError') this._fail(err, gen);
    });
    return promise;
  }

  async _consumeStream(gen, ctrl) {
    let pendingSamples = [];
    let moovPromise = null;
    this._demuxer = new Fmp4Demuxer({
      onMoov: info => { moovPromise = this._configureDecoders(info, gen); },
      onSamples: samples => { pendingSamples.push(...samples); },
      onError: err => this._fail(err, gen),
    });
    const res = await fetch(this._url, { signal: ctrl.signal });
    if (!this._isCurrent(gen)) return;
    if (!res.ok || !res.body) throw new Error('fMP4 fetch failed: HTTP ' + res.status);
    // A server-seeked fMP4 must explicitly communicate its normalized origin.
    // Without a verified origin, decode from the source start and skip preroll.
    const originHeader = res.headers?.get?.('X-Biro-Timeline-Origin-Sec');
    if (originHeader !== null && originHeader !== undefined && originHeader !== '' && Number.isFinite(Number(originHeader))) {
      this._ptsBaseOffsetSec = Number(originHeader);
    } else if (/\/remux(?:\?|#|$)/i.test(this._url) && this._startSec > 0.5) {
      throw new Error('Server seek did not provide a verified timeline origin');
    }
    const durHeader = Number(res.headers?.get?.('X-Biro-Timeline-Duration-Sec'));
    if (Number.isFinite(durHeader) && durHeader > 0) this._setDuration(durHeader);
    const reader = res.body.getReader();
    this._reader = reader;
    try {
      while (this._isCurrent(gen)) {
        const { done, value } = await reader.read();
        if (!this._isCurrent(gen)) break;
        if (done) {
          if (!this._demuxer?.hasMoof || this._demuxer._buf.byteLength > 0 || this._demuxer._pendingMoof) {
            throw new Error('Incomplete or non-fragmented MP4 stream');
          }
          await this._flushDecoders(gen);
          if (!this._isCurrent(gen)) return;
          if (!this._decodedFrames) throw new Error('No video frames decoded');
          this._inputEof = true;
          this._checkDrained();
          break;
        }
        this._demuxer.append(value);
        if (!this._isCurrent(gen)) break;
        if (moovPromise) {
          const ok = await moovPromise;
          moovPromise = null;
          if (!ok || !this._isCurrent(gen)) break;
        }
        if (pendingSamples.length) {
          // Preserve per-track decode order and avoid stalling on a long video
          // traf before audio samples in the same fragment can be submitted.
          const batch = pendingSamples.sort((a, b) => a.dtsUs - b.dtsUs || (a.trackType === 'audio' ? -1 : 1));
          pendingSamples = [];
          await this._feedSamples(batch, gen);
        }
      }
    } finally {
      if (this._reader === reader) this._reader = null;
      try { reader.releaseLock?.(); } catch {}
    }
  }

  _isCurrent(gen) { return gen === this._loadGen && !this._destroyed && this._active; }

  _setDuration(sec) {
    if (Number.isFinite(sec) && sec > 0) {
      this._duration = sec;
      this._onDurationChange?.(sec);
    }
  }

  async _configureDecoders(info, gen) {
    if (!this._isCurrent(gen)) return false;
    if (!Number.isFinite(this._duration) && this._ptsBaseOffsetSec === 0) this._setDuration(info.durationSec);
    const v = info.videoTrack;
    if (!v?.codec) { this._fail(new Error('fMP4 stream contains no supported video track'), gen); return false; }
    let vc = { codec: v.codec, codedWidth: v.width || undefined, codedHeight: v.height || undefined,
      hardwareAcceleration: 'prefer-hardware', optimizeForLatency: true };
    if (v.description?.byteLength) vc.description = v.description;
    let support = await VideoDecoder.isConfigSupported(vc);
    if (!this._isCurrent(gen)) return false;
    if (!support?.supported) {
      delete vc.optimizeForLatency;
      support = await VideoDecoder.isConfigSupported(vc);
      if (!this._isCurrent(gen)) return false;
    }
    if (!support?.supported) {
      // Preserve compatibility when the preferred configuration is unavailable;
      // no-preference is still a real supported configuration, never a proof of CPU/GPU.
      vc={...vc,hardwareAcceleration:'no-preference'};
      support=await VideoDecoder.isConfigSupported(vc);
      if(!this._isCurrent(gen))return false;
    }
    if (!support?.supported) throw new Error('VideoDecoder rejected codec "' + v.codec + '"');
    this._decoderPreference=vc.hardwareAcceleration;
    this._codec = v.codec; this._width = v.width || 0; this._height = v.height || 0;
    this._videoDecoder = new VideoDecoder({
      output: frame => this._onVideoFrame(frame, gen),
      error: err => this._fail(err, gen),
    });
    this._videoDecoder.configure(vc);
    this._videoDecoder.addEventListener?.('dequeue', () => this._notifyBackpressure());
    const a = info.audioTrack;
    this._hasAudio = Boolean(a?.codec);
    if (this._hasAudio) {
      const AudioCtxCtor = globalThis.AudioContext || globalThis.webkitAudioContext;
      if (typeof AudioDecoder !== 'function' || typeof EncodedAudioChunk !== 'function' || !AudioCtxCtor) {
        throw new Error('Audio track is present but WebCodecs audio decoding is unavailable');
      }
      const ac = { codec: a.codec, sampleRate: a.sampleRate || 48000, numberOfChannels: a.numberOfChannels || 2 };
      if (a.description?.byteLength) ac.description = a.description;
      const supported = await AudioDecoder.isConfigSupported(ac);
      if (!this._isCurrent(gen)) return false;
      if (!supported?.supported) throw new Error('Unsupported WebCodecs audio track: ' + a.codec);
      if (!this._audioCtx || this._audioCtx.state === 'closed') {
        this._audioCtx = new AudioCtxCtor();
        this._gainNode = this._audioCtx.createGain();
        this._gainNode.gain.value = this._muted ? 0 : this._volume;
        this._gainNode.connect(this._audioCtx.destination);
      }
      this._audioDecoder = new AudioDecoder({
        output: data => this._onAudioData(data, gen),
        error: err => this._fail(err || new Error('Audio decoder failed'), gen),
      });
      this._audioDecoder.configure(ac);this._audioCodec=a.codec;
      this._audioDecoder.addEventListener?.('dequeue', () => this._notifyBackpressure());
      if (this._playing && this._audioCtx.state === 'suspended') {
        // A user gesture may be required. Show a poster rather than consuming
        // the media silently while audio output is suspended.
        this._audioCtx.resume().then(() => this._notifyBackpressure()).catch(() => {});
      }
    }
    this._startRenderLoop();
    return this._isCurrent(gen);
  }

  async _feedSamples(samples, gen) {
    for (const s of samples) {
      if (!this._isCurrent(gen)) return;
      if (s.trackType === 'video' && this._videoDecoder?.state === 'configured') {
        if (!this._gotFirstVideoKey) {
          if (!s.isKey) continue;
          this._gotFirstVideoKey = true;
        }
        while (this._isCurrent(gen) &&
          (this._videoDecoder.decodeQueueSize >= MAX_FRAME_QUEUE || this._videoQueue.length >= MAX_FRAME_QUEUE)) {
          await this._waitForBackpressure(16);
        }
        if (!this._isCurrent(gen) || this._videoDecoder?.state !== 'configured') return;
        this._videoDecoder.decode(new EncodedVideoChunk({
          type: s.isKey ? 'key' : 'delta', timestamp: s.ptsUs,
          duration: s.durationUs > 0 ? s.durationUs : undefined, data: s.data,
        }));
      } else if (s.trackType === 'audio' && this._audioDecoder?.state === 'configured') {
        while (this._isCurrent(gen) &&
          (this._audioDecoder.decodeQueueSize >= 24 || this._audioAheadSec() > 3)) {
          await this._waitForBackpressure(16);
        }
        if (!this._isCurrent(gen) || this._audioDecoder?.state !== 'configured') return;
        this._audioDecoder.decode(new EncodedAudioChunk({
          type: 'key', timestamp: s.ptsUs,
          duration: s.durationUs > 0 ? s.durationUs : undefined, data: s.data,
        }));
      }
    }
  }

  _onVideoFrame(frame, gen) {
    if (!this._isCurrent(gen)) { frame.close(); return; }
    const ptsSec = Number(frame.timestamp) / 1e6 + this._ptsBaseOffsetSec;
    const durationSec = Number(frame.duration) > 0 ? Number(frame.duration) / 1e6 : 0;
    if (!Number.isFinite(ptsSec)) { frame.close(); this._fail(new Error('Invalid video PTS'), gen); return; }
    this._decodedFrames++;
    if (ptsSec < this._targetSec - 0.001) {
      this._discardedPreroll++;
      frame.close(); this._notifyBackpressure(); return;
    }
    // Actual decoded VideoFrame format/geometry/color, not the MP4 header.
    // Hardware vs software is intentionally unknown; format can also be null for opaque surfaces.
    const color=frame.colorSpace;
    this._decoderFrameInfo={codedWidth:frame.codedWidth||null,codedHeight:frame.codedHeight||null,
      displayWidth:frame.displayWidth||null,displayHeight:frame.displayHeight||null,format:frame.format||null,
      nominalSurfaceBitDepth:['I420','I422','I444','NV12','RGBA','RGBX','BGRA','BGRX'].includes(frame.format)?8:
        /^(?:I420|I422|I444)P10$/.test(frame.format||'')?10:/^(?:I420|I422|I444)P12$/.test(frame.format||'')?12:null,
      color:color?{primaries:color.primaries??null,transfer:color.transfer??null,matrix:color.matrix??null,fullRange:color.fullRange??null}:null};
    if (frame.displayWidth) this._width = frame.displayWidth;
    if (frame.displayHeight) this._height = frame.displayHeight;
    if (this._videoQueue.length >= MAX_FRAME_QUEUE * 3) {
      frame.close(); this._fail(new Error('Decoded frame queue overflow'), gen); return;
    }
    this._videoQueue.push({ frame, ptsSec, durationSec });
    this._videoQueue.sort((a,b) => a.ptsSec - b.ptsSec);
    this._lastVideoEndSec = Math.max(this._lastVideoEndSec, ptsSec + durationSec);
  }

  _onAudioData(data, gen) {
    try {
      if (!this._isCurrent(gen) || !this._audioCtx) return;
      const count = data.numberOfFrames, channels = data.numberOfChannels, rate = data.sampleRate;
      if (!count || !channels || !rate) return;
      const pts = Number(data.timestamp) / 1e6 + this._ptsBaseOffsetSec;
      if (!Number.isFinite(pts)) throw new Error('Invalid audio PTS');
      if (pts + count/rate <= this._targetSec) return;
      const skip = Math.max(0, Math.min(count - 1, Math.ceil((this._targetSec - pts) * rate)));
      const output = this._audioCtx.createBuffer(channels, count - skip, rate);
      for (let ch = 0; ch < channels; ch++) {
        const plane = new Float32Array(count);
        data.copyTo(plane, { planeIndex: ch, format: 'f32-planar' });
        output.getChannelData(ch).set(plane.subarray(skip));
      }
      this._pendingAudio.push({ buffer: output, ptsSec: pts + skip/rate });
      this._pendingAudio.sort((a,b) => a.ptsSec - b.ptsSec);
      if (this._audioAheadSec() > 8) throw new Error('Decoded audio queue overflow');
      this._notifyBackpressure();
    } catch (err) {
      this._fail(err, gen);
    } finally { data.close(); }
  }

  _audioAheadSec() {
    const pending = this._pendingAudio.reduce((sec, entry) => sec + entry.buffer.duration, 0);
    const scheduled = this._audioCtx ? Math.max(0, this._nextAudioCtxTime - this._audioCtx.currentTime) * this._playbackRate : 0;
    return pending + scheduled;
  }

  _scheduleAudio() {
    if (!this._hasAudio || !this._clockRunning || !this._audioCtx || this._audioCtx.state !== 'running') return;
    const ctx = this._audioCtx;
    while (this._pendingAudio.length && this._nextAudioCtxTime - ctx.currentTime < 0.35) {
      const { buffer, ptsSec } = this._pendingAudio.shift();
      const intended = this._audioAnchorCtxTime + (ptsSec - this._audioAnchorMediaSec) / this._playbackRate;
      const at = Math.max(ctx.currentTime + 0.003, intended, this._nextAudioCtxTime);
      const node = ctx.createBufferSource();
      node.buffer = buffer; node.playbackRate.value = this._playbackRate;
      node.connect(this._gainNode);
      this._audioNodes.add(node);
      node.onended = () => { this._audioNodes.delete(node); try { node.disconnect(); } catch {} this._notifyBackpressure(); };
      node.start(at);
      this._nextAudioCtxTime = at + buffer.duration / this._playbackRate;
    }
    this._notifyBackpressure();
  }

  _startRenderLoop() {
    if (this._rafId || typeof requestAnimationFrame !== 'function') return;
    const tick = () => {
      this._rafId = 0;
      if (this._destroyed || !this._active || this._ended) return;
      try { this._renderDueFrame(); } catch(err) { this._fail(err, this._loadGen); return; }
      if (this._active && !this._ended) this._rafId = requestAnimationFrame(tick);
    };
    this._rafId = requestAnimationFrame(tick);
  }

  _ensureClock() {
    if (!this._playing) return false;
    if (this._clockRunning) return true;
    if (this._hasAudio && !this._audioExhausted) {
      if (this._audioCtx?.state !== 'running') return false;
      if (!this._pendingAudio.length && !this._audioNodes.size) {
        if (!this._inputEof) return false;
        this._audioExhausted = true;
      } else {
        const firstPts = this._pendingAudio[0]?.ptsSec ?? this._currentTime;
        const anchor = Math.max(this._currentTime, Math.min(firstPts, this._videoQueue[0]?.ptsSec ?? firstPts));
        this._audioAnchorCtxTime = this._audioCtx.currentTime + 0.05;
        this._audioAnchorMediaSec = anchor;
        this._nextAudioCtxTime = Math.max(this._audioAnchorCtxTime, this._nextAudioCtxTime);
        this._anchorClock(anchor);
        this._clockRunning = true;
        this._scheduleAudio();
      }
    }
    if (!this._clockRunning) {
      this._anchorClock(this._currentTime);
      this._clockRunning = true;
    }
    this._buffering = false;
    return true;
  }

  _renderDueFrame() {
    if (!this._playing || !this._ensureClock()) {
      if (!this._posterDrawn && this._videoQueue.length) {
        const first = this._videoQueue.shift();
        this._drawAndCloseFrame(first);
        this._posterDrawn = true;
        this._notifyBackpressure();
      }
      return;
    }
    this._scheduleAudio();
    if (this._hasAudio && !this._audioExhausted && !this._audioNodes.size && !this._pendingAudio.length) {
      // Audio starving (or ended). Freeze at the last media clock and anchor
      // again on refill. When audio is exhausted at EOF use a monotonic clock
      // for the remainder of the video instead of jumping to the start.
      const current = this._getMediaClockSec();
      this._currentTime = Math.max(this._currentTime, current);
      this._anchorClock(this._currentTime);
      this._clockRunning = Boolean(this._inputEof);
      this._audioExhausted = Boolean(this._inputEof);
      if (!this._inputEof) {
        if (!this._buffering) { this._stallCount++; this._buffering = true; this._emitState('buffering'); }
        return;
      }
    }
    // Without audio, data starvation must not run the clock arbitrarily ahead.
    if (!this._videoQueue.length && !this._inputEof && (!this._hasAudio || this._audioExhausted) &&
      this._getMediaClockSec() >= this._lastVideoEndSec) {
      this._anchorClock(this._currentTime);
      this._clockRunning = false;
      if (!this._buffering) { this._stallCount++; this._buffering = true; this._emitState('buffering'); }
      return;
    }
    const nowSec = this._getMediaClockSec();
    while (this._videoQueue.length > 1 && this._videoQueue[1].ptsSec <= nowSec) {
      const stale = this._videoQueue.shift();
      stale.frame.close(); this._droppedFrames++; this._notifyBackpressure();
    }
    const head = this._videoQueue[0];
    if (head && head.ptsSec <= nowSec + 0.008) {
      this._videoQueue.shift(); this._drawAndCloseFrame(head); this._notifyBackpressure();
    }
    this._checkDrained();
  }

  _drawAndCloseFrame(item) {
    const { frame, ptsSec, durationSec } = item;
    try {
      if (this._canvas && this._ctx) {
        const w = frame.displayWidth || frame.codedWidth || this._width || 1920;
        const h = frame.displayHeight || frame.codedHeight || this._height || 1080;
        if (this._canvas.width !== w || this._canvas.height !== h) {
          this._canvas.width = w; this._canvas.height = h;
        }
        this._ctx.drawImage(frame, 0, 0, w, h);
      }
    } finally { frame.close(); }
    this._currentTime = ptsSec;
    this._lastVideoEndSec = Math.max(this._lastVideoEndSec, ptsSec + durationSec);
    this._posterDrawn = true;
    this._presentedFrames++;
    const now = performance.now();
    this._fpsWindowFrames++;
    const elapsed = now - this._fpsWindowStartMs;
    if (elapsed >= 1000) {
      this._fps = Number((this._fpsWindowFrames * 1000 / elapsed).toFixed(1));
      this._fpsWindowFrames = 0; this._fpsWindowStartMs = now;
    }
    if (now - this._lastTimeEmitMs >= 120 || !this._readyEmitted) {
      this._lastTimeEmitMs = now;
      this._onTimeUpdate?.(this._currentTime, this._duration);
    }
    if (!this._readyEmitted) {
      this._readyEmitted = true;
      this._settleReady(true);
      this._onReady?.({ codec: this._codec, width: this._width, height: this._height, duration: this._duration });
      // If audio resume needs user interaction the first frame is still shown;
      // make play/pause controls truthful and do not silently run without audio.
      if (this._hasAudio && this._audioCtx?.state !== 'running') this._playing = false;
      this._emitState(this._playing ? 'playing' : 'ready');
    }
  }

  _checkDrained() {
    if (!this._inputEof || !this._playing || this._ended || this._videoQueue.length ||
        this._pendingAudio.length || this._audioNodes.size) return;
    if (this._clockRunning && this._getMediaClockSec() + 0.002 < this._lastVideoEndSec) return;
    this._ended = true;
    this._playing = false;
    this._clockRunning = false;
    this._currentTime = Math.max(this._currentTime, this._lastVideoEndSec);
    if (!Number.isFinite(this._duration)) this._setDuration(this._currentTime);
    this._onTimeUpdate?.(this._currentTime, this._duration);
    this._emitState('ended');
  }

  _anchorClock(mediaSec) {
    this._clockAnchorMediaSec = mediaSec;
    this._clockAnchorPerfMs = performance.now();
  }

  _getMediaClockSec() {
    if (!this._clockRunning || !this._playing) return this._clockAnchorMediaSec;
    const ctx = this._audioCtx;
    if (this._hasAudio && !this._audioExhausted && ctx?.state === 'running' && this._audioAnchorCtxTime != null) {
      const t = ctx.getOutputTimestamp?.();
      const outputTime = t && Number.isFinite(t.contextTime) && t.contextTime > 0 ? t.contextTime : ctx.currentTime;
      return this._audioAnchorMediaSec + Math.max(0, outputTime - this._audioAnchorCtxTime) * this._playbackRate;
    }
    return this._clockAnchorMediaSec + Math.max(0, performance.now() - this._clockAnchorPerfMs) / 1000 * this._playbackRate;
  }

  play() {
    if (this._destroyed || !this._active || this._playing) return;
    if (this._ended) { this.seek(0, { autoplay: true }).catch(() => {}); return; }
    this._playing = true;
    if (this._audioCtx?.state === 'suspended') this._audioCtx.resume().catch(err => this._fail(err, this._loadGen));
    if (!this._clockRunning) this._anchorClock(this._currentTime);
    this._startRenderLoop(); this._emitState('playing');
  }

  pause() {
    if (!this._active || this._destroyed || !this._playing) return;
    const cur = this._getMediaClockSec();
    this._playing = false;
    this._currentTime = cur; this._anchorClock(cur);
    if (this._audioCtx?.state === 'running') this._audioCtx.suspend().catch(() => {});
    // AudioContext suspends its own timeline and scheduled nodes. They can
    // resume in-place; silent media must re-anchor the monotonic clock.
    if (!this._hasAudio || this._audioExhausted) this._clockRunning = false;
    this._emitState('paused');
  }

  setPlaybackRate(rate) {
    const clamped = Math.max(0.25, Math.min(4, Number(rate) || 1));
    if (clamped === this._playbackRate) return;
    const cur = this._playing ? this._getMediaClockSec() : this._currentTime;
    this._playbackRate = clamped;
    // Old AudioBufferSources were scheduled on the previous rate. Do not
    // mutate them in place; rebuild at the same source position instead.
    this.seek(cur).catch(err => this._fail(err, this._loadGen));
  }

  setVolume(vol, muted = false) {
    this._volume = Math.max(0, Math.min(1, Number.isFinite(vol) ? vol : 1));
    this._muted = Boolean(muted);
    if (this._gainNode) this._gainNode.gain.value = this._muted ? 0 : this._volume;
  }

  async seek(sec, { autoplay = this._playing } = {}) {
    if (this._destroyed || !this._url) return false;
    const target = Math.max(0, Number(sec) || 0);
    const { url, serverSeek } = buildSeekUrl(this._url, target);
    return this.load(url, { startSec: serverSeek ? target : 0, targetSec: target,
      playbackRate: this._playbackRate, autoplay });
  }

  getTelemetry() {
    const end = this._videoQueue.reduce((max, x) => Math.max(max, x.ptsSec + x.durationSec), this._currentTime);
    const videoAhead = Math.max(0, end - this._getMediaClockSec());
    const audioAhead = this._hasAudio && !this._audioExhausted ? this._audioAheadSec() : videoAhead;
    return { active: this._active, codec: this._codec, width: this._width, height: this._height,
      decoderObservation:{status:'unknown',hardwarePreference:this._decoderPreference,
        selectedCodec:this._codec,selectedAudioCodec:this._audioCodec,
        decodedFrame:this._decodedFrames>0?this._decoderFrameInfo:null,
        firstFramePresented:Boolean(this._readyEmitted&&this._presentedFrames>0)},
      decodedFrames: this._decodedFrames, presentedFrames: this._presentedFrames,
      droppedFrames: this._droppedFrames, discardedPreroll: this._discardedPreroll,
      fps: this._fps, stallCount: this._stallCount,
      queueSize: this._videoQueue.length + (this._videoDecoder?.decodeQueueSize || 0),
      bufferAheadSec: Math.min(videoAhead, audioAhead), videoAheadSec: videoAhead, audioAheadSec: audioAhead,
      currentTime: this._currentTime, duration: this._duration, ended: this._ended };
  }

  destroy() {
    if (this._destroyed) return;
    this._destroyed = true;
    this._loadGen++;
    this._cleanupPipeline();
    if (this._audioCtx && this._audioCtx.state !== 'closed') this._audioCtx.close().catch(() => {});
    this._audioCtx = null; this._gainNode = null; this._ctx = null; this._canvas = null;
  }

  async _flushDecoders(gen) {
    const work = [];
    if (this._videoDecoder?.state === 'configured') work.push(this._videoDecoder.flush());
    if (this._audioDecoder?.state === 'configured') work.push(this._audioDecoder.flush());
    await Promise.all(work);
    if (!this._isCurrent(gen)) return;
  }

  _settleReady(ok) {
    if (this._startTimer) { clearTimeout(this._startTimer); this._startTimer = null; }
    const ready = this._ready; this._ready = null;
    ready?.resolve(Boolean(ok));
  }

  _cleanupPipeline() {
    this._active = false; this._clockRunning = false;
    this._decoderFrameInfo=null;this._decoderPreference=null;this._audioCodec=null;
    this._settleReady(false);
    if (this._rafId && typeof cancelAnimationFrame === 'function') cancelAnimationFrame(this._rafId);
    this._rafId = 0;
    this._abortCtrl?.abort(); this._abortCtrl = null;
    if (this._reader) this._reader.cancel().catch(() => {});
    this._reader = null;
    for (const entry of this._videoQueue.splice(0)) { try { entry.frame.close(); } catch {} }
    this._pendingAudio.length = 0;
    for (const node of this._audioNodes) { try { node.stop(); node.disconnect(); } catch {} }
    this._audioNodes.clear(); this._audioAnchorCtxTime = null; this._audioAnchorMediaSec = null; this._nextAudioCtxTime = 0;
    for (const decoder of [this._videoDecoder, this._audioDecoder]) {
      try { if (decoder && decoder.state !== 'closed') decoder.close(); } catch {}
    }
    this._videoDecoder = null; this._audioDecoder = null; this._demuxer = null;
    this._notifyBackpressure();
  }

  _waitForBackpressure(ms) {
    return new Promise(resolve => {
      const done = () => { clearTimeout(timer); resolve(); };
      const timer = setTimeout(() => {
        const idx = this._bpResolvers.indexOf(done);
        if (idx >= 0) this._bpResolvers.splice(idx, 1);
        resolve();
      }, ms);
      this._bpResolvers.push(done);
    });
  }
  _notifyBackpressure() {
    const pending = this._bpResolvers.splice(0);
    for (const fn of pending) fn();
  }
  _emitState(name) { this._onStateChange?.(name); }
  _fail(err, gen) {
    if (!this._isCurrent(gen)) return;
    this._cleanupPipeline();
    this._playing = false;
    this._emitState('error');
    this._onError?.(err instanceof Error ? err : new Error(String(err)));
  }
}
