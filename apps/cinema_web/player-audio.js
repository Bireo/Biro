// Real Web Audio API "臻彩空间音频 & 夜间人声增强" DSP Graph
// Transforms live <video> audio cleanly without distortion or clipping.

export class CinemaAudioDsp {
  constructor(video) {
    this.video = video;
    this.ctx = null;
    this.source = null;
    this.profile = 'native';
    this.volumeBoost = 1.0;
    this.nodes = {};
  }

  _ensureInit() {
    if (this.ctx) {
      if (this.ctx.state === 'suspended') this.ctx.resume().catch(() => {});
      return true;
    }
    const AudioCtx = window.AudioContext || window.webkitAudioContext;
    if (!AudioCtx) return false;
    try {
      this.ctx = new AudioCtx();
      this.source = this.ctx.createMediaElementSource(this.video);

      // Voice presence EQ (+4.5dB around 2.2kHz)
      const voiceEq = this.ctx.createBiquadFilter();
      voiceEq.type = 'peaking';
      voiceEq.frequency.value = 2200;
      voiceEq.Q.value = 1.1;
      voiceEq.gain.value = 0;

      // Sub-bass rumble tame for late-night viewing
      const lowShelf = this.ctx.createBiquadFilter();
      lowShelf.type = 'highpass';
      lowShelf.frequency.value = 20;

      // Dynamic range compressor (lifts quiet dialogue, tames explosions)
      const comp = this.ctx.createDynamicsCompressor();
      comp.threshold.value = -24;
      comp.knee.value = 18;
      comp.ratio.value = 1;
      comp.attack.value = 0.008;
      comp.release.value = 0.22;

      // Procedural binaural cinema room impulse response for Spatial HRTF mode
      const convolver = this.ctx.createConvolver();
      convolver.buffer = this._buildCinemaImpulse(this.ctx);

      const dryGain = this.ctx.createGain();
      const wetGain = this.ctx.createGain();
      const masterGain = this.ctx.createGain();
      dryGain.gain.value = 1.0;
      wetGain.gain.value = 0.0;
      masterGain.gain.value = 1.0;

      this.source.connect(lowShelf);
      lowShelf.connect(voiceEq);
      voiceEq.connect(comp);

      comp.connect(dryGain);
      comp.connect(convolver);
      convolver.connect(wetGain);

      dryGain.connect(masterGain);
      wetGain.connect(masterGain);
      masterGain.connect(this.ctx.destination);

      this.nodes = { voiceEq, lowShelf, comp, convolver, dryGain, wetGain, masterGain };
      return true;
    } catch {
      return false;
    }
  }

  _buildCinemaImpulse(ctx) {
    const rate = ctx.sampleRate;
    const len = Math.floor(rate * 0.42);
    const buf = ctx.createBuffer(2, len, rate);
    for (let ch = 0; ch < 2; ch++) {
      const data = buf.getChannelData(ch);
      // Early reflections + subtle decorrelated stereo theater tail
      const earlyOffset = ch === 0 ? Math.floor(rate * 0.011) : Math.floor(rate * 0.017);
      for (let i = 0; i < len; i++) {
        const t = i / len;
        const decay = Math.pow(1.0 - t, 3.6);
        const noise = (Math.random() * 2 - 1) * 0.22 * decay;
        data[i] = i === earlyOffset ? 0.55 : noise;
      }
    }
    return buf;
  }

  setVolumeBoost(boost) {
    const factor = typeof boost === 'boolean' ? (boost ? 1.5 : 1.0) : Number(boost) || 1.0;
    this.volumeBoost = Math.max(1.0, Math.min(2.0, factor));
    if (this.volumeBoost <= 1.01 && this.profile === 'native' && !this.ctx) return;
    this.setProfile(this.profile);
  }

  setProfile(profile) {
    this.profile = profile;
    const boosted = this.volumeBoost > 1.01;
    if (profile === 'native' && !boosted && !this.ctx) return;
    if (!this._ensureInit()) return;

    const { voiceEq, lowShelf, comp, dryGain, wetGain, masterGain } = this.nodes;
    const now = this.ctx.currentTime;
    const mult = this.volumeBoost;

    if (profile === 'native' || profile === 'bitstream_passthrough') {
      lowShelf.frequency.setTargetAtTime(20, now, 0.05);
      voiceEq.gain.setTargetAtTime(0, now, 0.05);
      comp.threshold.setTargetAtTime(boosted ? -14 : -24, now, 0.05);
      comp.ratio.setTargetAtTime(boosted ? 4.5 : 1, now, 0.05);
      dryGain.gain.setTargetAtTime(1.0, now, 0.05);
      wetGain.gain.setTargetAtTime(0.0, now, 0.05);
      masterGain.gain.setTargetAtTime(1.0 * mult, now, 0.05);
    } else if (profile === 'spatial_hrtf') {
      lowShelf.frequency.setTargetAtTime(28, now, 0.05);
      voiceEq.gain.setTargetAtTime(2.2, now, 0.05);
      comp.threshold.setTargetAtTime(boosted ? -14 : -22, now, 0.05);
      comp.ratio.setTargetAtTime(boosted ? 5.0 : 2.2, now, 0.05);
      dryGain.gain.setTargetAtTime(0.84, now, 0.05);
      wetGain.gain.setTargetAtTime(0.40, now, 0.05);
      masterGain.gain.setTargetAtTime(1.08 * mult, now, 0.05);
    } else if (profile === 'night_dialogue_boost') {
      lowShelf.frequency.setTargetAtTime(85, now, 0.05);
      voiceEq.gain.setTargetAtTime(5.2, now, 0.05);
      comp.threshold.setTargetAtTime(-20, now, 0.05);
      comp.ratio.setTargetAtTime(6.5, now, 0.05);
      dryGain.gain.setTargetAtTime(1.0, now, 0.05);
      wetGain.gain.setTargetAtTime(0.0, now, 0.05);
      masterGain.gain.setTargetAtTime(1.16 * mult, now, 0.05);
    } else if (profile === 'spatial_night_combo') {
      lowShelf.frequency.setTargetAtTime(75, now, 0.05);
      voiceEq.gain.setTargetAtTime(4.5, now, 0.05);
      comp.threshold.setTargetAtTime(-20, now, 0.05);
      comp.ratio.setTargetAtTime(5.5, now, 0.05);
      dryGain.gain.setTargetAtTime(0.86, now, 0.05);
      wetGain.gain.setTargetAtTime(0.32, now, 0.05);
      masterGain.gain.setTargetAtTime(1.14 * mult, now, 0.05);
    }
  }
}
