/* "Lo-fi beats to yap to": eight bars of synthesized music for the two cards that are
   about sound. It never starts by itself. Both cards share one player, so whatever you
   change in one you hear in the other. */
import { useSyncExternalStore } from "react"

import { audio } from "@/lib/sounds"

type State = {
  on: boolean
  /** Full stereo, or the narrow mono a headset drops to while its own mic is in use. */
  crisp: boolean
  /** Somebody is talking. */
  hushed: boolean
  /** 0 to 100, and left alone while hushed. */
  volume: number
}

let state: State = { on: false, crisp: true, hushed: false, volume: 68 }
const listeners = new Set<() => void>()

type Deck = {
  ctx: AudioContext
  wide: GainNode
  call: GainNode
  master: GainNode
  ears: [AnalyserNode, AnalyserNode]
  source?: AudioBufferSourceNode
}
let deck: Deck | undefined
let song: Promise<AudioBuffer> | undefined

const loudness = () => (state.hushed ? 0 : (state.volume / 100) ** 1.6 * 2)

function change(next: Partial<State>) {
  state = { ...state, ...next }
  if (deck) {
    const now = deck.ctx.currentTime
    const glide = (gain: GainNode, to: number, seconds: number) =>
      gain.gain.setTargetAtTime(to, now, seconds)
    glide(deck.master, state.on ? loudness() : 0, state.on ? 0.045 : 0.09)
    glide(deck.wide, state.crisp ? 1 : 0, 0.05)
    glide(deck.call, state.crisp ? 0 : 1, 0.05)
  }
  listeners.forEach((notify) => notify())
}

export const setCrisp = (crisp: boolean) => change({ crisp })
export const setHushed = (hushed: boolean) => change({ hushed })
export const setVolume = (volume: number) => change({ volume })

export function toggleMusic(on = !state.on) {
  if (on === state.on) return
  if (on) void start()
  else {
    const source = deck?.source
    if (deck) deck.source = undefined
    window.setTimeout(() => source?.stop(), 600)
  }
  change({ on })
}

/** Writes the song ahead of the click, while the pointer is still on its way. */
export const warmUp = () => (song ??= render())

async function start() {
  const output = audio()
  if (!output) return
  deck ??= build(output.ctx, output.ctx.destination)
  const buffer = await warmUp()
  if (!state.on || deck.source) return
  const source = deck.ctx.createBufferSource()
  source.buffer = buffer
  source.loop = true
  source.connect(deck.wide)
  source.connect(deck.call)
  source.start()
  deck.source = source
  change({})
}

function build(ctx: AudioContext, out: AudioNode): Deck {
  const gain = (value: number) => {
    const node = ctx.createGain()
    node.gain.value = value
    return node
  }
  const master = gain(0)
  master.connect(out)
  const wide = gain(1)
  wide.connect(master)

  // Call quality: folded to mono, and nothing below a phone or above one.
  const call = gain(0)
  call.channelCount = 1
  call.channelCountMode = "explicit"
  let last: AudioNode = call
  for (const [type, frequency] of [
    ["highpass", 420],
    ["highpass", 420],
    ["lowpass", 2700],
    ["lowpass", 2700],
  ] as const) {
    const filter = ctx.createBiquadFilter()
    filter.type = type
    filter.frequency.value = frequency
    last.connect(filter)
    last = filter
  }
  const crunch = ctx.createWaveShaper()
  crunch.curve = Float32Array.from({ length: 257 }, (_, i) =>
    Math.tanh((i / 128 - 1) * 4)
  )
  last.connect(crunch)
  crunch.connect(gain(0.42)).connect(master)

  const split = ctx.createChannelSplitter(2)
  const listen = gain(1)
  listen.channelCount = 2
  listen.channelCountMode = "explicit"
  master.connect(listen).connect(split)
  const ears = [0, 1].map((channel) => {
    const ear = ctx.createAnalyser()
    ear.fftSize = FFT
    ear.smoothingTimeConstant = 0.72
    split.connect(ear, channel)
    return ear
  }) as [AnalyserNode, AnalyserNode]

  return { ctx, wide, call, master, ears }
}

const FFT = 512
const bins = new Uint8Array(FFT / 2)

/** How loud each band is right now, 0 to 1, for the bars beside the headphones. */
export function readBands(channel: 0 | 1, bands: Float32Array) {
  if (!deck?.source) return false
  deck.ears[channel].getByteFrequencyData(bins)
  for (let i = 0; i < bands.length; i++) {
    // Bands widen as they climb, the way ears hear them.
    const at = (n: number) => Math.round(2 * 40 ** (n / bands.length))
    let peak = 0
    for (let bin = at(i); bin <= at(i + 1); bin++) {
      peak = Math.max(peak, bins[bin] ?? 0)
    }
    bands[i] = peak / 255
  }
  return true
}

/* ---------- The song ---------- */

const BEAT = 60 / 76
const midi = (note: number) => 440 * 2 ** ((note - 69) / 12)

/* Fmaj9, Em7, Dm9, Cmaj9, then the same with a different way home. */
const CHORDS = [
  { bass: 41, notes: [57, 60, 64, 67] },
  { bass: 40, notes: [55, 59, 62, 67] },
  { bass: 38, notes: [53, 57, 60, 64] },
  { bass: 36, notes: [52, 55, 59, 62] },
  { bass: 41, notes: [57, 60, 64, 67] },
  { bass: 40, notes: [56, 59, 62, 66] },
  { bass: 45, notes: [55, 60, 64, 67] },
  { bass: 43, notes: [53, 57, 59, 64] },
]
/* A few notes per bar, as [beat, note]. */
const MELODY = [
  [
    [1.5, 76],
    [2, 79],
    [3, 76],
  ],
  [
    [1.5, 74],
    [2.5, 71],
  ],
  [
    [1.5, 72],
    [2, 76],
    [3, 74],
    [3.5, 72],
  ],
  [
    [2, 71],
    [3, 67],
  ],
  [
    [1.5, 76],
    [2, 79],
    [3, 84],
  ],
  [
    [1.5, 83],
    [2.5, 80],
  ],
  [
    [1.5, 76],
    [2, 79],
    [3, 76],
    [3.5, 72],
  ],
  [
    [2, 74],
    [3, 71],
  ],
]

const RATE = 44100
const BAR = 4 * BEAT
/** Long enough for a bar's last notes to ring out over the next one. */
const TAIL = 2.6

/** One bar on its own. Eight small mixes finish several times sooner than a big one. */
function renderBar(bar: number) {
  const ctx = new OfflineAudioContext(2, Math.ceil((BAR + TAIL) * RATE), RATE)
  const warm = ctx.createBiquadFilter()
  warm.type = "lowpass"
  warm.frequency.value = 3200
  warm.connect(ctx.destination)

  const note = (
    out: AudioNode,
    type: OscillatorType,
    frequency: number,
    at: number,
    length: number,
    peak: number,
    pan: number,
    detune = 0
  ) => {
    const osc = ctx.createOscillator()
    osc.type = type
    osc.frequency.value = frequency
    osc.detune.value = detune
    const env = ctx.createGain()
    env.gain.setValueAtTime(0, at)
    env.gain.linearRampToValueAtTime(peak, at + 0.012)
    env.gain.exponentialRampToValueAtTime(0.0006, at + length)
    const place = ctx.createStereoPanner()
    place.pan.value = pan
    osc.connect(env).connect(place).connect(out)
    osc.start(at)
    osc.stop(at + length)
    return osc
  }
  // Two slightly different pianos, one for each ear.
  const keys = (key: number, at: number, length: number, level: number) => {
    const pitch = midi(key)
    note(warm, "sine", pitch, at, length, level, -0.8, -7)
    note(warm, "sine", pitch, at, length, level, 0.8, 7)
    note(warm, "sine", pitch * 2, at, length * 0.45, level * 0.3, 0)
    note(warm, "sine", pitch * 4, at, 0.16, level * 0.16, 0)
  }

  const { bass, notes } = CHORDS[bar]
  notes.forEach((key, i) => {
    keys(key, i * 0.014, BEAT * 3.4, 0.078)
    keys(key, BEAT * 2.5 + i * 0.01, BEAT * 1.7, 0.05)
  })
  note(ctx.destination, "sine", midi(bass), 0, BEAT * 2.2, 0.15, 0)
  note(ctx.destination, "sine", midi(bass), BEAT * 2.5, BEAT * 1.4, 0.12, 0)

  for (const [at, key] of MELODY[bar]) {
    const side = at % 1 ? 0.7 : -0.6
    note(warm, "triangle", midi(key), at * BEAT, 1.1, 0.1, side)
    // The echo comes back in the other ear.
    note(warm, "triangle", midi(key), (at + 0.75) * BEAT, 0.8, 0.042, -side)
  }

  const hiss = ctx.createBuffer(1, RATE, RATE)
  const grain = hiss.getChannelData(0)
  for (let i = 0; i < grain.length; i++) grain[i] = Math.random() * 2 - 1
  const brush = (
    at: number,
    length: number,
    level: number,
    cutoff: number,
    pan: number
  ) => {
    const source = ctx.createBufferSource()
    source.buffer = hiss
    const filter = ctx.createBiquadFilter()
    filter.type = cutoff > 4000 ? "highpass" : "bandpass"
    filter.frequency.value = cutoff
    const env = ctx.createGain()
    env.gain.setValueAtTime(level, at)
    env.gain.exponentialRampToValueAtTime(0.0006, at + length)
    const place = ctx.createStereoPanner()
    place.pan.value = pan
    source.connect(filter).connect(env).connect(place).connect(ctx.destination)
    source.start(at, Math.random() * 0.5, length)
  }
  for (const [at, level] of [
    [0, 0.26],
    [2.62, 0.19],
  ]) {
    const kick = note(ctx.destination, "sine", 46, at * BEAT, 0.24, level, 0)
    kick.frequency.setValueAtTime(118, at * BEAT)
    kick.frequency.exponentialRampToValueAtTime(46, at * BEAT + 0.09)
  }
  for (let beat = 0; beat < 4; beat++) {
    if (beat % 2) brush(beat * BEAT, 0.17, 0.15, 1900, -0.1)
    // Late off-beats are what makes it slouch.
    brush(beat * BEAT, 0.045, 0.045, 7600, 0.6)
    brush((beat + 0.6) * BEAT, 0.06, 0.032, 7600, -0.6)
  }
  return ctx.startRendering()
}

/** Lays the bars end to end and folds the last one's tail back over the first. */
async function render() {
  const bars = await Promise.all(CHORDS.map((_, bar) => renderBar(bar)))
  const length = Math.round(CHORDS.length * BAR * RATE)
  const loop = new AudioBuffer({
    length,
    numberOfChannels: 2,
    sampleRate: RATE,
  })
  for (const channel of [0, 1]) {
    const mix = loop.getChannelData(channel)
    bars.forEach((bar, i) => {
      const start = Math.round(i * BAR * RATE)
      const from = bar.getChannelData(channel)
      for (let j = 0; j < from.length; j++) mix[(start + j) % length] += from[j]
    })
  }
  return loop
}

export function useJukebox() {
  return useSyncExternalStore(
    (notify) => {
      listeners.add(notify)
      return () => listeners.delete(notify)
    },
    () => state
  )
}
