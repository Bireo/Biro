/**
 * Zero-dependency WebCodecs 4K Hardware Decode Engine + Incremental fMP4 (ISO-BMFF) Demuxer.
 * Inspired by mediabunny & libmedia architectures for low-memory 4K GPU decoding in browsers.
 */

const MAX_FRAME_QUEUE = 8;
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
 * Probe real 3840x2160 hardware decoding capabilities via WebCodecs VideoDecoder.
 */
export async function probeWebCodecs4kSupport() {
  const empty = { supported: false, hardware: false };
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
          const isHw = hw.config?.hardwareAcceleration !== 'prefer-software';
          return { supported: true, hardware: isHw };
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
          return { supported: true, hardware: false };
        }
      } catch {
        // try next profile
      }
    }
    return { supported: false, hardware: false };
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
 * Production WebCodecs 4K Hardware Decode Player.
 */
export class WebCodecsPlayer {
  constructor({
    canvas = null,
    onTimeUpdate = null,
    onDurationChange = null,
    onStateChange = null,
    onError = null,
    onReady = null,
  } = {}) {
    this._canvas = canvas;
    this._ctx = canvas ? canvas.getContext('2d', { alpha: false, desynchronized: true }) : null;
    this._onTimeUpdate = onTimeUpdate;
    this._onDurationChange = onDurationChange;
    this._onStateChange = onStateChange;
    this._onError = onError;
    this._onReady = onReady;

    this._destroyed = false;
    this._active = false;
    this._playing = false;
    this._ended = false;
    this._url = '';
    this._startSec = 0;
    this._playbackRate = 1;
    this._volume = 1;
    this._muted = false;

    this._abortCtrl = null;
    this._reader = null;
    this._demuxer = null;
    this._videoDecoder = null;
    this._audioDecoder = null;
    this._videoConfig = null;
    this._audioConfig = null;
    this._gotFirstVideoKey = false;
    this._readyEmitted = false;
    this._ptsBaseOffsetSec = null;
    this._skipUntilSec = 0;

    // Bounded decoded VideoFrame queue (always closed immediately on render/drop/flush/destroy)
    this._videoQueue = [];
    this._bpResolvers = [];

    // Audio playback via Web Audio API
    this._audioCtx = null;
    this._gainNode = null;
    this._audioNodes = new Set();
    this._audioAnchorCtxTime = null;
    this._audioAnchorMediaSec = null;
    this._nextAudioCtxTime = 0;

    // Monotonic presentation clock anchor
    this._clockAnchorPerfMs = 0;
    this._clockAnchorMediaSec = 0;

    // Telemetry & RAF loop
    this._rafId = 0;
    this._codec = '';
    this._width = 0;
    this._height = 0;
    this._decodedFrames = 0;
    this._droppedFrames = 0;
    this._fps = 0;
    this._fpsWindowFrames = 0;
    this._fpsWindowStartMs = 0;
    this._currentTime = 0;
    this._duration = NaN;
    this._lastTimeEmitMs = 0;
    this._loadGen = 0;
  }

  async load(url, { startSec = 0, playbackRate = 1 } = {}) {
    if (this._destroyed) return;
    const gen = ++this._loadGen;
    this._cleanupPipeline();

    if (typeof VideoDecoder !== 'function' || typeof EncodedVideoChunk !== 'function') {
      this._fail(new Error('WebCodecs VideoDecoder is not supported in this browser'), gen);
      return;
    }

    this._url = String(url || '');
    this._startSec = Math.max(0, Number(startSec) || 0);
    this._playbackRate = Math.max(0.25, Math.min(4, Number(playbackRate) || 1));
    this._active = true;
    this._ended = false;
    this._readyEmitted = false;
    this._gotFirstVideoKey = false;
    this._ptsBaseOffsetSec = null;
    this._currentTime = this._startSec;
    this._duration = NaN;
    this._decodedFrames = 0;
    this._droppedFrames = 0;
    this._fps = 0;
    this._fpsWindowFrames = 0;
    this._fpsWindowStartMs = performance.now();

    this._anchorClock(this._startSec);
    this._emitState('loading');

    const abortCtrl = new AbortController();
    this._abortCtrl = abortCtrl;

    let pendingSamples = [];
    let moovPromise = null;

    this._demuxer = new Fmp4Demuxer({
      onMoov: (info) => {
        moovPromise = this._configureDecoders(info, gen);
      },
      onSamples: (samples) => {
        pendingSamples.push(...samples);
      },
      onError: (err) => {
        this._fail(err, gen);
      },
    });

    try {
      const res = await fetch(this._url, { signal: abortCtrl.signal });
      if (gen !== this._loadGen || this._destroyed) return;
      if (!res.ok || !res.body) {
        throw new Error(`fMP4 fetch failed: HTTP ${res.status}`);
      }

      const reader = res.body.getReader();
      this._reader = reader;

      while (gen === this._loadGen && !this._destroyed) {
        const { done, value } = await reader.read();
        if (gen !== this._loadGen || this._destroyed) break;
        if (done) {
          if (!this._demuxer?.hasMoof) {
            throw new Error('Non-fragmented or empty MP4 stream: EOF before any moof box');
          }
          await this._flushDecoders(gen);
          this._ended = true;
          this._emitState('ended');
          break;
        }

        this._demuxer.append(value);
        if (gen !== this._loadGen || this._destroyed || !this._active) break;

        if (moovPromise) {
          const ok = await moovPromise;
          moovPromise = null;
          if (!ok || gen !== this._loadGen || this._destroyed) break;
        }

        if (pendingSamples.length > 0) {
          const batch = pendingSamples;
          pendingSamples = [];
          await this._feedSamples(batch, gen);
        }
      }
    } catch (err) {
      if (err?.name === 'AbortError' || gen !== this._loadGen || this._destroyed) return;
      this._fail(err instanceof Error ? err : new Error(String(err)), gen);
    }
  }

  async _configureDecoders(info, gen) {
    if (gen !== this._loadGen || this._destroyed) return false;
    if (Number.isFinite(info.durationSec) && info.durationSec > 0) {
      this._duration = info.durationSec;
      this._onDurationChange?.(this._duration);
    }

    const vTrack = info.videoTrack;
    if (!vTrack || !vTrack.codec) {
      this._fail(new Error('fMP4 stream contains no supported video track'), gen);
      return false;
    }

    const videoConfig = {
      codec: vTrack.codec,
      codedWidth: vTrack.width || undefined,
      codedHeight: vTrack.height || undefined,
      hardwareAcceleration: 'prefer-hardware',
    };
    if (vTrack.description && vTrack.description.byteLength > 0) {
      videoConfig.description = vTrack.description;
    }

    let support = null;
    try {
      support = await VideoDecoder.isConfigSupported(videoConfig);
    } catch (err) {
      this._fail(new Error(`VideoDecoder config check failed: ${err?.message || err}`), gen);
      return false;
    }
    if (gen !== this._loadGen || this._destroyed) return false;
    if (!support?.supported) {
      this._fail(new Error(`VideoDecoder rejected codec "${vTrack.codec}"`), gen);
      return false;
    }

    this._codec = vTrack.codec;
    this._width = vTrack.width || 0;
    this._height = vTrack.height || 0;
    this._videoConfig = videoConfig;

    this._videoDecoder = new VideoDecoder({
      output: (frame) => this._onVideoFrame(frame, gen),
      error: (err) => this._fail(err instanceof Error ? err : new Error(String(err)), gen),
    });
    try {
      this._videoDecoder.configure(videoConfig);
    } catch (err) {
      this._fail(new Error(`VideoDecoder.configure failed: ${err?.message || err}`), gen);
      return false;
    }

    // Optional AudioDecoder for tight A/V sync
    const aTrack = info.audioTrack;
    const AudioCtxCtor = globalThis.AudioContext || globalThis.webkitAudioContext;
    if (
      aTrack &&
      aTrack.codec &&
      typeof AudioDecoder === 'function' &&
      typeof EncodedAudioChunk === 'function' &&
      typeof AudioCtxCtor === 'function'
    ) {
      const audioConfig = {
        codec: aTrack.codec,
        sampleRate: aTrack.sampleRate || 48000,
        numberOfChannels: aTrack.numberOfChannels || 2,
      };
      if (aTrack.description && aTrack.description.byteLength > 0) {
        audioConfig.description = aTrack.description;
      }
      try {
        const aSup = await AudioDecoder.isConfigSupported(audioConfig);
        if (aSup?.supported && gen === this._loadGen && !this._destroyed) {
          this._audioConfig = audioConfig;
          if (!this._audioCtx || this._audioCtx.state === 'closed') {
            this._audioCtx = new AudioCtxCtor();
            this._gainNode = this._audioCtx.createGain();
            this._gainNode.gain.value = this._muted ? 0 : this._volume;
            this._gainNode.connect(this._audioCtx.destination);
          }
          this._audioDecoder = new AudioDecoder({
            output: (audioData) => this._onAudioData(audioData, gen),
            error: () => {
              // Gracefully fall back to monotonic video clock if audio decode errors
              this._closeAudioDecoderOnly();
            },
          });
          this._audioDecoder.configure(audioConfig);
        }
      } catch {
        // Audio is optional; continue with monotonic clock
      }
    }

    this._startRenderLoop();
    return true;
  }

  async _feedSamples(samples, gen) {
    for (const s of samples) {
      if (gen !== this._loadGen || this._destroyed || !this._active) return;

      if (s.trackType === 'video' && this._videoDecoder?.state === 'configured') {
        if (!this._gotFirstVideoKey) {
          if (!s.isKey) continue;
          this._gotFirstVideoKey = true;
        }

        // Apply strict bounded queue backpressure so RAM & GPU textures never spike
        while (
          gen === this._loadGen &&
          !this._destroyed &&
          this._active &&
          this._videoDecoder?.state === 'configured' &&
          (this._videoDecoder.decodeQueueSize > MAX_FRAME_QUEUE ||
            this._videoQueue.length >= MAX_FRAME_QUEUE)
        ) {
          await this._waitForBackpressure(12);
        }
        if (gen !== this._loadGen || this._destroyed || this._videoDecoder?.state !== 'configured') {
          return;
        }

        try {
          const chunk = new EncodedVideoChunk({
            type: s.isKey ? 'key' : 'delta',
            timestamp: s.ptsUs,
            duration: s.durationUs > 0 ? s.durationUs : undefined,
            data: s.data,
          });
          this._videoDecoder.decode(chunk);
        } catch (err) {
          this._fail(err instanceof Error ? err : new Error(String(err)), gen);
          return;
        }
      } else if (s.trackType === 'audio' && this._audioDecoder?.state === 'configured') {
        if (this._audioDecoder.decodeQueueSize > 32) {
          await this._waitForBackpressure(8);
        }
        if (gen !== this._loadGen || this._destroyed || this._audioDecoder?.state !== 'configured') {
          continue;
        }
        try {
          const chunk = new EncodedAudioChunk({
            type: 'key',
            timestamp: s.ptsUs,
            duration: s.durationUs > 0 ? s.durationUs : undefined,
            data: s.data,
          });
          this._audioDecoder.decode(chunk);
        } catch {
          this._closeAudioDecoderOnly();
        }
      }
    }
  }

  _onVideoFrame(frame, gen) {
    if (gen !== this._loadGen || this._destroyed || !this._active) {
      frame.close();
      return;
    }

    const rawPtsSec = (frame.timestamp || 0) / 1e6;
    if (this._ptsBaseOffsetSec === null) {
      // If remux server reset timestamps to ~0 on ?start=X, preserve absolute timeline
      this._ptsBaseOffsetSec =
        this._startSec > 2 && rawPtsSec < this._startSec * 0.5
          ? this._startSec - rawPtsSec
          : 0;
      const firstSec = rawPtsSec + this._ptsBaseOffsetSec;
      this._currentTime = firstSec;
      this._anchorClock(firstSec);
    }

    const ptsSec = rawPtsSec + this._ptsBaseOffsetSec;
    if (this._skipUntilSec > 0 && ptsSec + 0.04 < this._skipUntilSec) {
      frame.close();
      this._notifyBackpressure();
      return;
    }
    this._skipUntilSec = 0;

    this._decodedFrames++;
    if (frame.displayWidth) this._width = frame.displayWidth;
    if (frame.displayHeight) this._height = frame.displayHeight;

    // Hard cap safety: never allow unbounded VideoFrame accumulation
    while (this._videoQueue.length >= MAX_FRAME_QUEUE) {
      const evicted = this._videoQueue.shift();
      evicted?.frame?.close();
      this._droppedFrames++;
    }

    this._videoQueue.push({ frame, ptsSec });
    // Keep presentation order
    if (
      this._videoQueue.length > 1 &&
      this._videoQueue[this._videoQueue.length - 2].ptsSec > ptsSec
    ) {
      this._videoQueue.sort((a, b) => a.ptsSec - b.ptsSec);
    }

    if (!this._readyEmitted) {
      this._readyEmitted = true;
      this._onReady?.({
        codec: this._codec,
        width: this._width,
        height: this._height,
        duration: this._duration,
      });
      this._emitState(this._playing ? 'playing' : 'ready');
    }
  }

  _onAudioData(audioData, gen) {
    try {
      if (
        gen !== this._loadGen ||
        this._destroyed ||
        !this._active ||
        !this._audioCtx ||
        !this._gainNode ||
        this._audioCtx.state === 'closed'
      ) {
        return;
      }

      const numFrames = audioData.numberOfFrames;
      const numChannels = audioData.numberOfChannels;
      const sampleRate = audioData.sampleRate;
      if (!numFrames || !numChannels || !sampleRate) return;

      const rawPtsSec = (audioData.timestamp || 0) / 1e6;
      const baseOffset = this._ptsBaseOffsetSec ?? 0;
      const ptsSec = rawPtsSec + baseOffset;
      if (this._skipUntilSec > 0 && ptsSec + 0.04 < this._skipUntilSec) return;

      const buffer = this._audioCtx.createBuffer(numChannels, numFrames, sampleRate);
      const fmt = audioData.format || 'f32-planar';

      if (fmt === 'f32-planar') {
        for (let ch = 0; ch < numChannels; ch++) {
          audioData.copyTo(buffer.getChannelData(ch), { planeIndex: ch, format: 'f32-planar' });
        }
      } else {
        // Interleaved fallback: convert via f32 buffer
        const interleaved = new Float32Array(numFrames * numChannels);
        audioData.copyTo(interleaved, { planeIndex: 0, format: 'f32' });
        for (let ch = 0; ch < numChannels; ch++) {
          const out = buffer.getChannelData(ch);
          for (let i = 0; i < numFrames; i++) {
            out[i] = interleaved[i * numChannels + ch];
          }
        }
      }

      const nowCtx = this._audioCtx.currentTime;
      if (this._audioAnchorCtxTime === null) {
        this._audioAnchorCtxTime = nowCtx + 0.05;
        this._audioAnchorMediaSec = ptsSec;
        this._nextAudioCtxTime = this._audioAnchorCtxTime;
      }

      const targetCtxTime =
        this._audioAnchorCtxTime +
        (ptsSec - this._audioAnchorMediaSec) / this._playbackRate;
      const scheduleAt = Math.max(nowCtx + 0.005, Math.max(this._nextAudioCtxTime, targetCtxTime));

      const src = this._audioCtx.createBufferSource();
      src.buffer = buffer;
      src.playbackRate.value = this._playbackRate;
      src.connect(this._gainNode);
      this._audioNodes.add(src);
      src.onended = () => {
        this._audioNodes.delete(src);
        try {
          src.disconnect();
        } catch {
          // ignore
        }
      };
      src.start(scheduleAt);
      this._nextAudioCtxTime = scheduleAt + buffer.duration / this._playbackRate;
    } catch {
      // Ignore transient WebAudio scheduling failures; video clock stays active
    } finally {
      audioData.close();
    }
  }

  _startRenderLoop() {
    if (this._rafId || typeof requestAnimationFrame !== 'function') return;
    const tick = () => {
      this._rafId = 0;
      if (this._destroyed || !this._active) return;
      this._renderDueFrame();
      this._rafId = requestAnimationFrame(tick);
    };
    this._rafId = requestAnimationFrame(tick);
  }

  _renderDueFrame() {
    if (this._videoQueue.length === 0) return;

    // When paused before first frame is drawn, draw one poster frame immediately
    if (!this._playing) {
      if (this._fpsWindowFrames === 0 && this._videoQueue.length > 0) {
        const first = this._videoQueue.shift();
        this._drawAndCloseFrame(first.frame, first.ptsSec);
        this._notifyBackpressure();
      }
      return;
    }

    const nowSec = this._getMediaClockSec();

    // Drop stale frames if decoder fell behind presentation clock
    while (
      this._videoQueue.length > 1 &&
      this._videoQueue[1].ptsSec <= nowSec
    ) {
      const stale = this._videoQueue.shift();
      stale.frame.close();
      this._droppedFrames++;
      this._notifyBackpressure();
    }

    const head = this._videoQueue[0];
    if (head && head.ptsSec <= nowSec + 0.008) {
      this._videoQueue.shift();
      this._drawAndCloseFrame(head.frame, head.ptsSec);
      this._notifyBackpressure();
    }
  }

  _drawAndCloseFrame(frame, ptsSec) {
    try {
      if (this._canvas && this._ctx) {
        const w = frame.displayWidth || frame.codedWidth || this._width || 1920;
        const h = frame.displayHeight || frame.codedHeight || this._height || 1080;
        if (this._canvas.width !== w || this._canvas.height !== h) {
          this._canvas.width = w;
          this._canvas.height = h;
        }
        this._ctx.drawImage(frame, 0, 0, w, h);
      }
    } finally {
      // Zero GPU texture leaks: close frame immediately after draw
      frame.close();
    }

    this._currentTime = ptsSec;
    const nowMs = performance.now();
    this._fpsWindowFrames++;
    const elapsedMs = nowMs - this._fpsWindowStartMs;
    if (elapsedMs >= 1000) {
      this._fps = Number(((this._fpsWindowFrames * 1000) / elapsedMs).toFixed(1));
      this._fpsWindowFrames = 0;
      this._fpsWindowStartMs = nowMs;
    }
    if (nowMs - this._lastTimeEmitMs >= 120) {
      this._lastTimeEmitMs = nowMs;
      this._onTimeUpdate?.(this._currentTime);
    }
  }

  _anchorClock(mediaSec) {
    this._clockAnchorMediaSec = mediaSec;
    this._clockAnchorPerfMs = performance.now();
    if (this._audioCtx && this._audioCtx.state === 'running') {
      this._audioAnchorCtxTime = this._audioCtx.currentTime;
      this._audioAnchorMediaSec = mediaSec;
    }
  }

  _getMediaClockSec() {
    if (!this._playing) return this._clockAnchorMediaSec;
    if (
      this._audioCtx &&
      this._audioCtx.state === 'running' &&
      this._audioAnchorCtxTime !== null &&
      this._audioAnchorMediaSec !== null &&
      this._audioNodes.size > 0
    ) {
      const elapsed = Math.max(0, this._audioCtx.currentTime - this._audioAnchorCtxTime);
      return this._audioAnchorMediaSec + elapsed * this._playbackRate;
    }
    const elapsedSec = Math.max(0, (performance.now() - this._clockAnchorPerfMs) / 1000);
    return this._clockAnchorMediaSec + elapsedSec * this._playbackRate;
  }

  play() {
    if (this._destroyed || !this._active) return;
    if (this._playing) return;
    this._playing = true;
    this._anchorClock(this._currentTime);
    if (this._audioCtx && this._audioCtx.state === 'suspended') {
      this._audioCtx.resume().catch(() => {});
    }
    this._startRenderLoop();
    this._emitState('playing');
  }

  pause() {
    if (this._destroyed) return;
    const cur = this._getMediaClockSec();
    this._playing = false;
    this._currentTime = cur;
    this._anchorClock(cur);
    if (this._audioCtx && this._audioCtx.state === 'running') {
      this._audioCtx.suspend().catch(() => {});
    }
    this._emitState('paused');
  }

  setPlaybackRate(rate) {
    const clamped = Math.max(0.25, Math.min(4, Number(rate) || 1));
    const cur = this._getMediaClockSec();
    this._playbackRate = clamped;
    this._anchorClock(cur);
    for (const node of this._audioNodes) {
      try {
        node.playbackRate.value = clamped;
      } catch {
        // ignore
      }
    }
  }

  setVolume(vol, muted = false) {
    this._volume = Math.max(0, Math.min(1, Number.isFinite(vol) ? vol : 1));
    this._muted = Boolean(muted);
    if (this._gainNode) {
      this._gainNode.gain.value = this._muted ? 0 : this._volume;
    }
  }

  async seek(sec) {
    if (this._destroyed || !this._url) return;
    const targetSec = Math.max(0, Number(sec) || 0);
    const wasPlaying = this._playing;
    const { url: nextUrl, serverSeek } = buildSeekUrl(this._url, targetSec);
    this._skipUntilSec = serverSeek ? 0 : targetSec;
    this._playing = wasPlaying;
    await this.load(nextUrl, {
      startSec: serverSeek ? targetSec : 0,
      playbackRate: this._playbackRate,
    });
  }

  getTelemetry() {
    return {
      active: this._active,
      codec: this._codec,
      width: this._width,
      height: this._height,
      decodedFrames: this._decodedFrames,
      droppedFrames: this._droppedFrames,
      fps: this._fps,
      queueSize: this._videoQueue.length + (this._videoDecoder?.decodeQueueSize || 0),
      currentTime: this._currentTime,
      duration: this._duration,
    };
  }

  destroy() {
    if (this._destroyed) return;
    this._destroyed = true;
    this._loadGen++;
    this._cleanupPipeline();
    if (this._audioCtx && this._audioCtx.state !== 'closed') {
      this._audioCtx.close().catch(() => {});
    }
    this._audioCtx = null;
    this._gainNode = null;
    this._ctx = null;
    this._canvas = null;
  }

  async _flushDecoders(gen) {
    try {
      if (this._videoDecoder?.state === 'configured') {
        await this._videoDecoder.flush();
      }
      if (this._audioDecoder?.state === 'configured') {
        await this._audioDecoder.flush();
      }
    } catch {
      if (gen !== this._loadGen || this._destroyed) return;
    }
  }

  _closeAudioDecoderOnly() {
    if (this._audioDecoder) {
      try {
        if (this._audioDecoder.state !== 'closed') this._audioDecoder.close();
      } catch {
        // ignore
      }
      this._audioDecoder = null;
    }
  }

  _drainVideoQueue() {
    while (this._videoQueue.length > 0) {
      const item = this._videoQueue.shift();
      try {
        item?.frame?.close();
      } catch {
        // ignore
      }
    }
    this._notifyBackpressure();
  }

  _stopAudioNodes() {
    for (const node of this._audioNodes) {
      try {
        node.stop();
        node.disconnect();
      } catch {
        // ignore
      }
    }
    this._audioNodes.clear();
    this._audioAnchorCtxTime = null;
    this._audioAnchorMediaSec = null;
    this._nextAudioCtxTime = 0;
  }

  _cleanupPipeline() {
    this._active = false;
    if (this._rafId && typeof cancelAnimationFrame === 'function') {
      cancelAnimationFrame(this._rafId);
      this._rafId = 0;
    }
    if (this._abortCtrl) {
      try {
        this._abortCtrl.abort();
      } catch {
        // ignore
      }
      this._abortCtrl = null;
    }
    if (this._reader) {
      try {
        this._reader.cancel().catch(() => {});
      } catch {
        // ignore
      }
      this._reader = null;
    }
    this._drainVideoQueue();
    this._stopAudioNodes();

    if (this._videoDecoder) {
      try {
        if (this._videoDecoder.state !== 'closed') this._videoDecoder.close();
      } catch {
        // ignore
      }
      this._videoDecoder = null;
    }
    this._closeAudioDecoderOnly();
    this._demuxer = null;
  }

  _waitForBackpressure(ms) {
    return new Promise((resolve) => {
      const timer = setTimeout(() => {
        const idx = this._bpResolvers.indexOf(done);
        if (idx >= 0) this._bpResolvers.splice(idx, 1);
        resolve();
      }, ms);
      const done = () => {
        clearTimeout(timer);
        resolve();
      };
      this._bpResolvers.push(done);
    });
  }

  _notifyBackpressure() {
    if (this._bpResolvers.length === 0) return;
    const list = this._bpResolvers;
    this._bpResolvers = [];
    for (const fn of list) fn();
  }

  _emitState(stateName) {
    this._onStateChange?.(stateName);
  }

  _fail(err, gen) {
    if (gen !== this._loadGen || this._destroyed) return;
    this._cleanupPipeline();
    this._emitState('error');
    this._onError?.(err instanceof Error ? err : new Error(String(err)));
  }
}
