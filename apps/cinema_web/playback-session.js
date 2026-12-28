/** A source-generation and canonical media timeline shared by all adapters.
 *  The UI's streamLoadId mirrors this generation during migration.
 */
export class PlaybackSession {
  constructor() { this.generation = 0; this.phase = 'idle'; this.positionSec = 0; this.durationSec = null; this.originSec = 0; this.mode = 'source'; this._recovery = false; this.controller = new AbortController(); }
  begin(positionSec = 0, durationSec = null) {
    this.controller.abort();
    this.controller = new AbortController();
    this.generation++;
    this.phase = 'resolving';
    this.positionSec = Number.isFinite(positionSec) ? Math.max(0, positionSec) : 0;
    this.durationSec = Number.isFinite(durationSec) && durationSec > 0 ? durationSec : null;
    this.originSec = 0; this.mode = 'source'; this._recovery = false;
    return this.generation;
  }
  current(generation) { return this.generation === generation && !this.controller.signal.aborted; }
  close() { this.controller.abort(); this.generation++; this.phase = 'disposed'; this._recovery = false; return this.generation; }
  setTimeline(generation, { originSec = 0, durationSec = null, mode = 'source' } = {}) {
    if (!this.current(generation) || !Number.isFinite(originSec)) return false;
    this.originSec = originSec; this.mode = mode;
    if (Number.isFinite(durationSec) && durationSec > 0) this.durationSec = durationSec;
    return true;
  }
  fromLocalTime(seconds) { return Number.isFinite(seconds) ? Math.max(0, seconds + this.originSec) : this.positionSec; }
  toLocalTime(seconds) { return Math.max(0, seconds - this.originSec); }
  fromLocalDuration(seconds) { return this.durationSec ?? (Number.isFinite(seconds) && seconds > 0 ? Math.max(0, seconds + this.originSec) : 0); }
  confirm(generation, positionSec, phase = 'playing') {
    if (!this.current(generation) || !Number.isFinite(positionSec)) return false;
    this.positionSec = Math.max(0, positionSec); this.phase = phase; return true;
  }
  claimRecovery(generation) {
    if (!this.current(generation) || this._recovery) return false;
    this._recovery = true; this.phase = 'recovering'; return true;
  }
}
