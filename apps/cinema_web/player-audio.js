// Real Web Audio API "臻彩空间音频 & 夜间人声增强" DSP Graph
// True Mid-Side Stereo Widening + Cinema Sub-Bass Shelf + Early-Reflection Convolver + Dialogue Presence EQ.

export class CinemaAudioDsp {
  constructor(video) {
    this.video = video;
    this.ctx = null;
    this.source = null;
    this.profile = 'native';
    this.volumeBoost = 1.0;
    this.masterVolume = 1.0;
    this.nodes = {};
  }

  resume() {
    if (this.ctx && this.ctx.state === 'suspended') {
      this.ctx.resume().catch(() => {});
    }
  }

  _ensureInit() {
    if (this.ctx) {
      this.resume();
      return true;
    }
    const AudioCtx = window.AudioContext || window.webkitAudioContext;
    if (!AudioCtx) return false;
    try {
      this.ctx = new AudioCtx();
      this.source = this.ctx.createMediaElementSource(this.video);

      // 1. Sub-bass rumble filter (highpass for Dialogue mode, bypassed at 20Hz otherwise)
      const highpass = this.ctx.createBiquadFilter();
      highpass.type = 'highpass';
      highpass.frequency.value = 20;

      // 2. Cinema sub-bass warmth shelf (boosted in Surround mode)
      const bassShelf = this.ctx.createBiquadFilter();
      bassShelf.type = 'lowshelf';
      bassShelf.frequency.value = 95;
      bassShelf.gain.value = 0;

      // 3. Dialogue presence peaking EQ (2.4kHz) + Air/clarity shelf (4.0kHz)
      const voiceEq = this.ctx.createBiquadFilter();
      voiceEq.type = 'peaking';
      voiceEq.frequency.value = 2400;
      voiceEq.Q.value = 1.0;
      voiceEq.gain.value = 0;

      const airShelf = this.ctx.createBiquadFilter();
      airShelf.type = 'highshelf';
      airShelf.frequency.value = 4000;
      airShelf.gain.value = 0;

      // 4. Dynamic range compressor (lifts quiet dialogue, prevents clipping)
      const comp = this.ctx.createDynamicsCompressor();
      comp.threshold.value = -24;
      comp.knee.value = 16;
      comp.ratio.value = 1;
      comp.attack.value = 0.006;
      comp.release.value = 0.20;

      // 5. True Mid-Side Stereo Width Matrix:
      //    L_out = (1+w)/2 * L + (1-w)/2 * R = dryL + crossR
      //    R_out = (1-w)/2 * L + (1+w)/2 * R = crossL + dryR
      //    width = 1.0 -> pure original stereo; width = 1.85 -> wide cinema surround!
      const splitter = this.ctx.createChannelSplitter(2);
      const merger = this.ctx.createChannelMerger(2);
      const gainLL = this.ctx.createGain();
      const gainRR = this.ctx.createGain();
      const gainLR = this.ctx.createGain();
      const gainRL = this.ctx.createGain();
      gainLL.gain.value = 1.0;
      gainRR.gain.value = 1.0;
      gainLR.gain.value = 0.0;
      gainRL.gain.value = 0.0;

      // 6. Procedural decorrelated stereo cinema room early-reflection convolver + Haas R delay
      //    so even center-panned mono dialogue gains genuine audible 3D hall width!
      const convolver = this.ctx.createConvolver();
      convolver.buffer = this._buildCinemaImpulse(this.ctx);
      const haasSplit = this.ctx.createChannelSplitter(2);
      const haasMerge = this.ctx.createChannelMerger(2);
      const haasDelayR = this.ctx.createDelay(0.08);
      haasDelayR.delayTime.value = 0.014;

      const dryGain = this.ctx.createGain();
      const wetGain = this.ctx.createGain();
      const masterGain = this.ctx.createGain();
      dryGain.gain.value = 1.0;
      wetGain.gain.value = 0.0;
      masterGain.gain.value = 1.0;

      this.source.connect(highpass);
      highpass.connect(bassShelf);
      bassShelf.connect(voiceEq);
      voiceEq.connect(airShelf);
      airShelf.connect(comp);

      // Mid-Side stereo widening branch
      comp.connect(splitter);
      splitter.connect(gainLL, 0);
      splitter.connect(gainRL, 0);
      splitter.connect(gainRR, 1);
      splitter.connect(gainLR, 1);
      gainLL.connect(merger, 0, 0);
      gainLR.connect(merger, 0, 0);
      gainRR.connect(merger, 0, 1);
      gainRL.connect(merger, 0, 1);

      merger.connect(dryGain);
      merger.connect(haasSplit);
      haasSplit.connect(haasMerge, 0, 0);
      haasSplit.connect(haasDelayR, 1);
      haasDelayR.connect(haasMerge, 0, 1);
      haasMerge.connect(convolver);
      convolver.connect(wetGain);

      dryGain.connect(masterGain);
      wetGain.connect(masterGain);
      masterGain.connect(this.ctx.destination);

      this.nodes = {
        highpass,
        bassShelf,
        voiceEq,
        airShelf,
        comp,
        gainLL,
        gainRR,
        gainLR,
        gainRL,
        convolver,
        dryGain,
        wetGain,
        masterGain,
      };
      this.resume();
      return true;
    } catch {
      return false;
    }
  }

  _buildCinemaImpulse(ctx) {
    const rate = ctx.sampleRate;
    const len = Math.floor(rate * 0.48);
    const buf = ctx.createBuffer(2, len, rate);
    const tapsL = [0.013, 0.024, 0.039, 0.058];
    const tapsR = [0.017, 0.031, 0.047, 0.066];
    for (let ch = 0; ch < 2; ch++) {
      const data = buf.getChannelData(ch);
      const taps = ch === 0 ? tapsL : tapsR;
      for (let i = 0; i < len; i++) {
        const t = i / len;
        const decay = Math.pow(1.0 - t, 3.2);
        data[i] = (Math.random() * 2 - 1) * 0.28 * decay;
      }
      taps.forEach((sec, idx) => {
        const pos = Math.floor(rate * sec);
        if (pos < len) data[pos] += 0.62 * Math.pow(0.74, idx);
      });
    }
    return buf;
  }

  _setStereoWidth(width, now) {
    const { gainLL, gainRR, gainLR, gainRL } = this.nodes;
    const same = 0.5 * (1 + width);
    const cross = 0.5 * (1 - width);
    gainLL.gain.setTargetAtTime(same, now, 0.04);
    gainRR.gain.setTargetAtTime(same, now, 0.04);
    gainLR.gain.setTargetAtTime(cross, now, 0.04);
    gainRL.gain.setTargetAtTime(cross, now, 0.04);
  }

  setVolumeBoost(boost) {
    const factor = typeof boost === 'boolean' ? (boost ? 1.5 : 1.0) : Number(boost) || 1.0;
    this.volumeBoost = Math.max(1.0, Math.min(2.0, factor));
    if (this.volumeBoost <= 1.01 && this.masterVolume >= 0.99 && this.profile === 'native' && !this.ctx) return;
    this.setProfile(this.profile);
  }

  setMasterVolume(vol) {
    const clamped = Math.max(0.0, Math.min(1.0, Number(vol)));
    this.masterVolume = Number.isFinite(clamped) ? clamped : 1.0;
    if (this.masterVolume >= 0.99 && this.volumeBoost <= 1.01 && this.profile === 'native' && !this.ctx) return;
    this.setProfile(this.profile);
  }

  setProfile(profile) {
    this.profile = profile || 'native';
    const boosted = this.volumeBoost > 1.01;
    const attenuated = this.masterVolume < 0.99;
    if (this.profile === 'native' && !boosted && !attenuated && !this.ctx) return;
    if (!this._ensureInit()) return;
    this.resume();

    const { highpass, bassShelf, voiceEq, airShelf, comp, dryGain, wetGain, masterGain } = this.nodes;
    const now = this.ctx.currentTime;
    const mult = this.volumeBoost * this.masterVolume;

    if (this.profile === 'native' || this.profile === 'bitstream_passthrough') {
      highpass.frequency.setTargetAtTime(20, now, 0.04);
      bassShelf.gain.setTargetAtTime(0, now, 0.04);
      voiceEq.gain.setTargetAtTime(0, now, 0.04);
      airShelf.gain.setTargetAtTime(0, now, 0.04);
      comp.threshold.setTargetAtTime(boosted ? -14 : -24, now, 0.04);
      comp.ratio.setTargetAtTime(boosted ? 4.5 : 1, now, 0.04);
      this._setStereoWidth(1.0, now);
      dryGain.gain.setTargetAtTime(1.0, now, 0.04);
      wetGain.gain.setTargetAtTime(0.0, now, 0.04);
      masterGain.gain.setTargetAtTime(1.0 * mult, now, 0.04);
    } else if (this.profile === 'spatial_hrtf') {
      highpass.frequency.setTargetAtTime(28, now, 0.04);
      bassShelf.gain.setTargetAtTime(6.5, now, 0.04);
      voiceEq.gain.setTargetAtTime(2.2, now, 0.04);
      airShelf.gain.setTargetAtTime(3.0, now, 0.04);
      comp.threshold.setTargetAtTime(boosted ? -14 : -22, now, 0.04);
      comp.ratio.setTargetAtTime(boosted ? 5.0 : 2.8, now, 0.04);
      this._setStereoWidth(1.9, now);
      dryGain.gain.setTargetAtTime(0.76, now, 0.04);
      wetGain.gain.setTargetAtTime(0.58, now, 0.04);
      masterGain.gain.setTargetAtTime(1.16 * mult, now, 0.04);
    } else if (this.profile === 'night_dialogue_boost') {
      highpass.frequency.setTargetAtTime(145, now, 0.04);
      bassShelf.gain.setTargetAtTime(-4.5, now, 0.04);
      voiceEq.gain.setTargetAtTime(8.5, now, 0.04);
      airShelf.gain.setTargetAtTime(4.8, now, 0.04);
      comp.threshold.setTargetAtTime(-24, now, 0.04);
      comp.ratio.setTargetAtTime(6.5, now, 0.04);
      this._setStereoWidth(0.75, now);
      dryGain.gain.setTargetAtTime(1.0, now, 0.04);
      wetGain.gain.setTargetAtTime(0.0, now, 0.04);
      masterGain.gain.setTargetAtTime(1.28 * mult, now, 0.04);
    } else if (this.profile === 'spatial_night_combo') {
      highpass.frequency.setTargetAtTime(85, now, 0.04);
      bassShelf.gain.setTargetAtTime(1.5, now, 0.04);
      voiceEq.gain.setTargetAtTime(5.5, now, 0.04);
      airShelf.gain.setTargetAtTime(3.0, now, 0.04);
      comp.threshold.setTargetAtTime(-21, now, 0.04);
      comp.ratio.setTargetAtTime(5.5, now, 0.04);
      this._setStereoWidth(1.45, now);
      dryGain.gain.setTargetAtTime(0.86, now, 0.04);
      wetGain.gain.setTargetAtTime(0.32, now, 0.04);
      masterGain.gain.setTargetAtTime(1.18 * mult, now, 0.04);
    }
  }
}
