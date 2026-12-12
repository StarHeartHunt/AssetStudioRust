<script setup lang="ts">
import { ref, watch, onMounted, onBeforeUnmount } from 'vue';
import { Play, Pause, Square, Volume2, VolumeX, Repeat } from 'lucide-vue-next';
import type { AudioInfo } from '~/types/assetstudio';

const props = defineProps<{
  audioBase64: string;
  mimeType: string;
  info: AudioInfo;
}>();

const { state, persistUiSetting } = useAssetStudio();

const audioEl = ref<HTMLAudioElement | null>(null);
const canvasEl = ref<HTMLCanvasElement | null>(null);
const objectUrl = ref<string>('');
const playing = ref(false);
const loop = ref(false);
const volume = ref(0.8);
const muted = ref(false);
const currentTime = ref(0);
const duration = ref(props.info.length_sec || 0);
const decodeError = ref<string | null>(null);

let waveformPeaks: number[] = [];

function formatTime(sec: number): string {
  if (!Number.isFinite(sec) || sec < 0) return '00:00.00';
  const mins = Math.floor(sec / 60);
  const rem = sec % 60;
  const whole = Math.floor(rem);
  const centis = Math.floor((rem - whole) * 100);
  return `${String(mins).padStart(2, '0')}:${String(whole).padStart(2, '0')}.${String(centis).padStart(2, '0')}`;
}

function base64ToUint8Array(b64: string): Uint8Array<ArrayBuffer> {
  const bin = atob(b64);
  const out = new Uint8Array(new ArrayBuffer(bin.length));
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

function drawWaveform() {
  const canvas = canvasEl.value;
  if (!canvas) return;
  const ctx = canvas.getContext('2d');
  if (!ctx) return;

  const w = canvas.width;
  const h = canvas.height;
  ctx.clearRect(0, 0, w, h);

  const progress = duration.value > 0 ? Math.min(1, currentTime.value / duration.value) : 0;
  const playedX = Math.floor(w * progress);

  if (waveformPeaks.length === 0) {
    ctx.strokeStyle = 'rgba(148, 163, 184, 0.35)';
    ctx.beginPath();
    ctx.moveTo(0, h / 2);
    ctx.lineTo(w, h / 2);
    ctx.stroke();
    return;
  }

  const barW = w / waveformPeaks.length;
  for (let i = 0; i < waveformPeaks.length; i++) {
    const x = i * barW;
    const amp = Math.max(0.04, waveformPeaks[i] ?? 0) * (h * 0.86);
    const y = (h - amp) / 2;
    ctx.fillStyle = x <= playedX ? '#3b82f6' : 'rgba(148, 163, 184, 0.45)';
    ctx.fillRect(x, y, Math.max(1, barW - 1), amp);
  }
}

async function decodeWaveform(bytes: Uint8Array<ArrayBuffer>) {
  waveformPeaks = [];
  try {
    const audioCtx = new AudioContext();
    const copy: ArrayBuffer = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
    const decoded = await audioCtx.decodeAudioData(copy);
    const data = decoded.getChannelData(0);
    const buckets = 140;
    const step = Math.max(1, Math.floor(data.length / buckets));
    const peaks: number[] = [];
    for (let b = 0; b < buckets; b++) {
      let max = 0;
      const start = b * step;
      const end = Math.min(data.length, start + step);
      for (let i = start; i < end; i++) {
        const v = Math.abs(data[i] ?? 0);
        if (v > max) max = v;
      }
      peaks.push(max);
    }
    waveformPeaks = peaks;
    await audioCtx.close();
  } catch {
    waveformPeaks = [];
  }
  drawWaveform();
}

function loadSource() {
  if (objectUrl.value) {
    URL.revokeObjectURL(objectUrl.value);
    objectUrl.value = '';
  }
  decodeError.value = null;
  playing.value = false;
  currentTime.value = 0;
  duration.value = props.info.length_sec || 0;

  if (!props.audioBase64) {
    decodeError.value = 'Audio stream is empty or could not be decoded for browser playback.';
    return;
  }

  const bytes = base64ToUint8Array(props.audioBase64);
  const blob = new Blob([bytes], { type: props.mimeType || 'audio/wav' });
  objectUrl.value = URL.createObjectURL(blob);
  void decodeWaveform(bytes);

  const el = audioEl.value;
  if (el) {
    el.src = objectUrl.value;
    el.volume = muted.value ? 0 : volume.value;
    el.loop = loop.value;
    el.load();
    if (state.autoplayAudio) {
      void el.play().catch(() => {
        // autoplay may be blocked or format unsupported
      });
    }
  }
}

function togglePlay() {
  const el = audioEl.value;
  if (!el || !objectUrl.value) return;
  if (el.paused) {
    void el.play().catch((err) => {
      decodeError.value = `Playback error: ${err}`;
    });
  } else {
    el.pause();
  }
}

function stopPlayback() {
  const el = audioEl.value;
  if (!el) return;
  el.pause();
  el.currentTime = 0;
  currentTime.value = 0;
  playing.value = false;
  drawWaveform();
}

function onSeek(e: Event) {
  const el = audioEl.value;
  if (!el) return;
  const val = Number((e.target as HTMLInputElement).value);
  el.currentTime = val;
  currentTime.value = val;
  drawWaveform();
}

function onCanvasClick(e: MouseEvent) {
  const canvas = canvasEl.value;
  const el = audioEl.value;
  if (!canvas || !el || duration.value <= 0) return;
  const rect = canvas.getBoundingClientRect();
  const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
  el.currentTime = ratio * duration.value;
  currentTime.value = el.currentTime;
  drawWaveform();
}

function onVolumeChange(e: Event) {
  volume.value = Number((e.target as HTMLInputElement).value);
  muted.value = false;
  if (audioEl.value) audioEl.value.volume = volume.value;
}

function toggleMute() {
  muted.value = !muted.value;
  if (audioEl.value) audioEl.value.volume = muted.value ? 0 : volume.value;
}

function toggleLoop() {
  loop.value = !loop.value;
  if (audioEl.value) audioEl.value.loop = loop.value;
}

function toggleAutoplay() {
  state.autoplayAudio = !state.autoplayAudio;
  void persistUiSetting('autoplayAudio', state.autoplayAudio);
}

onMounted(() => {
  loadSource();
});

watch(
  () => [props.audioBase64, props.mimeType],
  () => loadSource()
);

onBeforeUnmount(() => {
  if (audioEl.value) {
    audioEl.value.pause();
    audioEl.value.src = '';
  }
  if (objectUrl.value) {
    URL.revokeObjectURL(objectUrl.value);
  }
});
</script>

<template>
  <div class="as-audio-stage">
    <div class="as-audio-card">
      <div style="display: flex; justify-content: space-between; align-items: baseline">
        <span style="font-weight: 600; font-size: 14px">{{ info.compression_format }} ({{ info.sound_type }})</span>
        <span style="font-family: var(--font-mono); font-size: 12px; color: var(--text-muted)">
          {{ formatTime(currentTime) }} / {{ formatTime(duration) }}
        </span>
      </div>

      <!-- Waveform -->
      <canvas
        ref="canvasEl"
        width="480"
        height="72"
        style="
          width: 100%;
          height: 72px;
          background: var(--surface-alt);
          border: 1px solid var(--border-subtle);
          border-radius: 6px;
          cursor: pointer;
        "
        title="Click to seek"
        @click="onCanvasClick"
      />

      <!-- Seek bar -->
      <input
        type="range"
        min="0"
        :max="Math.max(0.01, duration)"
        step="0.01"
        :value="currentTime"
        style="width: 100%; accent-color: var(--accent)"
        @input="onSeek"
      />

      <!-- Controls (aligned with FMODpanel) -->
      <div class="as-audio-controls">
        <button class="as-btn primary" @click="togglePlay">
          <Pause v-if="playing" :size="13" />
          <Play v-else :size="13" />
          {{ playing ? 'Pause' : 'Play' }}
        </button>
        <button class="as-btn" @click="stopPlayback">
          <Square :size="12" />
          Stop
        </button>
        <button class="as-btn" :class="{ active: loop }" @click="toggleLoop">
          <Repeat :size="12" />
          Loop
        </button>

        <div style="flex: 1" />

        <button class="as-btn" @click="toggleMute">
          <VolumeX v-if="muted || volume === 0" :size="13" />
          <Volume2 v-else :size="13" />
        </button>
        <input
          type="range"
          min="0"
          max="1"
          step="0.01"
          :value="muted ? 0 : volume"
          style="width: 88px; accent-color: var(--accent)"
          title="Volume"
          @input="onVolumeChange"
        />
        <span style="width: 34px; text-align: right; font-size: 11px; color: var(--text-muted)">
          {{ Math.round((muted ? 0 : volume) * 100) }}%
        </span>
      </div>

      <div class="as-audio-meta">
        <span>{{ info.sample_rate }} Hz · {{ info.channels }} ch · {{ info.bits_per_sample }}-bit</span>
        <span v-if="info.loop_start_ms !== null && info.loop_end_ms !== null">
          Loop: {{ info.loop_start_ms }}ms – {{ info.loop_end_ms }}ms
        </span>
        <label style="display: inline-flex; align-items: center; gap: 4px; cursor: pointer">
          <input type="checkbox" :checked="state.autoplayAudio" @change="toggleAutoplay" />
          Autoplay
        </label>
      </div>

      <div v-if="decodeError" style="color: #dc2626; font-size: 12px">{{ decodeError }}</div>

      <audio
        ref="audioEl"
        @play="playing = true"
        @pause="playing = false"
        @ended="playing = false"
        @loadedmetadata="duration = audioEl?.duration || info.length_sec"
        @timeupdate="currentTime = audioEl?.currentTime || 0; drawWaveform()"
        @error="decodeError = 'Browser audio element could not decode this format; try exporting to WAV.'"
      />
    </div>
  </div>
</template>
