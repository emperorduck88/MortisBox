import type { BuiltinRingtone } from "@/types/models";
import { toMediaUrl } from "@/api/tauri";

let sharedCtx: AudioContext | null = null;
let activeHtmlAudio: HTMLAudioElement | null = null;
let activeNodes: AudioNode[] = [];
let loopTimer: number | null = null;

function getAudioContext(): AudioContext {
  if (!sharedCtx || sharedCtx.state === "closed") {
    sharedCtx = new AudioContext();
  }
  if (sharedCtx.state === "suspended") {
    void sharedCtx.resume();
  }
  return sharedCtx;
}

export function stopRingtone(): void {
  if (loopTimer !== null) {
    window.clearInterval(loopTimer);
    loopTimer = null;
  }
  if (activeHtmlAudio) {
    activeHtmlAudio.pause();
    activeHtmlAudio.currentTime = 0;
    activeHtmlAudio = null;
  }
  for (const node of activeNodes) {
    try {
      if ("stop" in node && typeof (node as OscillatorNode).stop === "function") {
        (node as OscillatorNode).stop();
      }
      node.disconnect();
    } catch {
      // ignore already stopped nodes
    }
  }
  activeNodes = [];
}

function playNote(
  ctx: AudioContext,
  master: AudioNode,
  freq: number,
  startOffset: number,
  duration: number,
  type: OscillatorType,
  peakGain: number
) {
  const now = ctx.currentTime + startOffset;
  const osc = ctx.createOscillator();
  const gain = ctx.createGain();
  osc.type = type;
  osc.frequency.setValueAtTime(freq, now);

  gain.gain.setValueAtTime(0.0001, now);
  gain.gain.exponentialRampToValueAtTime(peakGain, now + 0.02);
  gain.gain.exponentialRampToValueAtTime(0.0001, now + duration);

  osc.connect(gain);
  gain.connect(master);
  osc.start(now);
  osc.stop(now + duration + 0.04);

  activeNodes.push(osc, gain);
}

/**
 * Play loud, clear built-in synthesized ringtones (~2s melody) or a user-selected custom audio file.
 */
export async function playRingtone(
  ringtone: BuiltinRingtone,
  customPath?: string
): Promise<void> {
  if (ringtone === "custom" && customPath) {
    try {
      if (activeHtmlAudio) {
        activeHtmlAudio.pause();
      }
      const audio = new Audio(toMediaUrl(`abs:${customPath}`));
      audio.volume = 1.0;
      activeHtmlAudio = audio;
      await audio.play();
      return;
    } catch {
      // Fallback to crystal chime if custom file cannot be played
    }
  }

  const ctx = getAudioContext();
  const comp = ctx.createDynamicsCompressor();
  const master = ctx.createGain();
  master.gain.setValueAtTime(0.9, ctx.currentTime);
  comp.connect(master);
  master.connect(ctx.destination);
  activeNodes.push(comp, master);

  switch (ringtone) {
    case "marimba": {
      // Two bright warm phrases (~2.1s)
      const seq = [
        [523.25, 0.0, 0.34],
        [659.25, 0.16, 0.34],
        [783.99, 0.32, 0.42],
        [1046.5, 0.5, 0.55],
        [659.25, 1.08, 0.32],
        [783.99, 1.24, 0.36],
        [1046.5, 1.42, 0.72],
      ];
      for (const [f, t, d] of seq) {
        playNote(ctx, comp, f, t, d, "triangle", 0.65);
        playNote(ctx, comp, f * 2, t, d * 0.6, "sine", 0.18);
      }
      break;
    }
    case "pulse": {
      // Crisp double-burst meeting alert (~2.0s)
      const seq = [
        [880, 0.0, 0.16],
        [1174.66, 0.18, 0.18],
        [1318.51, 0.38, 0.35],
        [880, 0.92, 0.16],
        [1174.66, 1.1, 0.18],
        [1318.51, 1.3, 0.55],
      ];
      for (const [f, t, d] of seq) {
        playNote(ctx, comp, f, t, d, "sine", 0.58);
        playNote(ctx, comp, f * 1.5, t, d * 0.5, "triangle", 0.22);
      }
      break;
    }
    case "zen": {
      // Rich resonant singing bowl (~2.6s)
      playNote(ctx, comp, 432, 0.0, 1.4, "sine", 0.58);
      playNote(ctx, comp, 648, 0.03, 1.15, "sine", 0.28);
      playNote(ctx, comp, 864, 0.06, 0.9, "triangle", 0.16);
      playNote(ctx, comp, 540, 1.1, 1.5, "sine", 0.52);
      playNote(ctx, comp, 810, 1.14, 1.25, "sine", 0.24);
      break;
    }
    case "crystal":
    default: {
      // Clear bright two-phrase chime (~2.2s)
      const seq = [
        [1046.5, 0.0, 0.42],
        [1318.5, 0.18, 0.45],
        [1567.98, 0.36, 0.58],
        [1046.5, 1.05, 0.42],
        [1318.5, 1.23, 0.45],
        [1567.98, 1.41, 0.78],
      ];
      for (const [f, t, d] of seq) {
        playNote(ctx, comp, f, t, d, "sine", 0.56);
        playNote(ctx, comp, f * 2, t, d * 0.45, "sine", 0.14);
      }
      break;
    }
  }
}

/**
 * Play ringtone immediately and repeat every few seconds (up to `maxLoops`) until `stopRingtone()` is called.
 */
export function startRingtoneLoop(
  ringtone: BuiltinRingtone,
  customPath?: string,
  maxLoops = 5
): void {
  stopRingtone();
  let played = 1;
  void playRingtone(ringtone, customPath);

  loopTimer = window.setInterval(() => {
    if (played >= maxLoops) {
      if (loopTimer !== null) {
        window.clearInterval(loopTimer);
        loopTimer = null;
      }
      return;
    }
    played++;
    void playRingtone(ringtone, customPath);
  }, 3200);
}

export const RINGTONE_OPTIONS: Array<{
  key: BuiltinRingtone;
  label: string;
  desc: string;
}> = [
  { key: "crystal", label: "清脆风铃", desc: "响亮清脆的双段三音风铃（默认）" },
  { key: "marimba", label: "木琴旋律", desc: "温暖饱满的 C-E-G-C 提醒旋律" },
  { key: "pulse", label: "极客脉冲", desc: "清晰干脆，适合重要会议提醒" },
  { key: "zen", label: "禅意钵音", desc: "浑厚长尾共鸣，适合护眼/喝水提醒" },
  { key: "custom", label: "自定义音频", desc: "选择本地 MP3 / WAV 文件" },
];
