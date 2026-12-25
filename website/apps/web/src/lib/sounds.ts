/* Every sound is synthesized the moment someone asks for it. There are no audio
   files, nothing plays on its own, and it all works offline. */

type Ctx = BaseAudioContext
/** Schedules itself on `out` from `at`, and returns how long it lasts in seconds. */
type Sound = (ctx: Ctx, out: AudioNode, at: number) => number

function gain(ctx: Ctx, out: AudioNode, value = 0) {
  const node = ctx.createGain()
  node.gain.value = value
  node.connect(out)
  return node
}

function osc(
  ctx: Ctx,
  out: AudioNode,
  type: OscillatorType,
  from: number,
  to: number
) {
  const node = ctx.createOscillator()
  node.type = type
  node.connect(out)
  node.start(from)
  node.stop(to)
  return node
}

/** Straight lines between [seconds after `at`, value] points. */
function draw(param: AudioParam, at: number, points: [number, number][]) {
  param.setValueAtTime(points[0][1], at + points[0][0])
  for (const [t, value] of points.slice(1)) {
    param.linearRampToValueAtTime(value, at + t)
  }
}

const noiseCache = new WeakMap<Ctx, AudioBuffer>()
function noise(ctx: Ctx, out: AudioNode, from: number, to: number) {
  let buffer = noiseCache.get(ctx)
  if (!buffer) {
    buffer = ctx.createBuffer(1, ctx.sampleRate, ctx.sampleRate)
    const data = buffer.getChannelData(0)
    for (let i = 0; i < data.length; i++) data[i] = Math.random() * 2 - 1
    noiseCache.set(ctx, buffer)
  }
  const node = ctx.createBufferSource()
  node.buffer = buffer
  node.loop = true
  node.connect(out)
  node.start(from)
  node.stop(to)
  return node
}

/* ---------- A tiny voice: buzzing vocal cords through three moving formants ---------- */

type Vowel = "a" | "e" | "i" | "o" | "u"
type Formants = [number, number, number]

/** Scaled up from an adult's, because the speaker is very small. */
const VOWELS: Record<Vowel, Formants> = {
  a: [960, 2050, 3300],
  e: [640, 2450, 3400],
  i: [360, 2950, 3700],
  o: [620, 1150, 3100],
  u: [400, 1050, 2900],
}
/** The "y" every yap starts on, and the closed lips it ends on. */
const GLIDE: Formants = [330, 2850, 3700]
const LIPS: Formants = [400, 1050, 2600]

function syllable(
  ctx: Ctx,
  out: AudioNode,
  at: number,
  {
    pitch,
    length,
    vowel,
    from = VOWELS[vowel],
    to = VOWELS[vowel],
    level = 1,
  }: {
    pitch: number
    length: number
    vowel: Vowel
    from?: Formants
    to?: Formants
    level?: number
  }
) {
  const end = at + length
  const mouth = gain(ctx, out)
  draw(mouth.gain, at, [
    [0, 0],
    [0.014, level],
    [length * 0.72, level * 0.9],
    [length - 0.008, 0],
  ])

  const cords = ctx.createGain()
  cords.gain.value = 0.5
  const voice = osc(ctx, cords, "sawtooth", at, end)
  draw(voice.frequency, at, [
    [0, pitch * 0.88],
    [length * 0.38, pitch * 1.22],
    [length, pitch * 0.82],
  ])

  const target = VOWELS[vowel]
  const levels = [1.5, 1.05, 0.45]
  target.forEach((frequency, i) => {
    const formant = ctx.createBiquadFilter()
    formant.type = "bandpass"
    formant.Q.value = [5, 9, 10][i]
    draw(formant.frequency, at, [
      [0, from[i]],
      [length * 0.36, frequency],
      [length * 0.7, frequency],
      [length, to[i]],
    ])
    cords.connect(formant)
    formant.connect(gain(ctx, mouth, levels[i]))
  })
  // A little chest under the squeak.
  const body = ctx.createBiquadFilter()
  body.type = "lowpass"
  body.frequency.value = pitch * 1.6
  cords.connect(body)
  body.connect(gain(ctx, mouth, 0.35))
}

/** The breath of a "p" as the lips open again. */
function pop(ctx: Ctx, out: AudioNode, at: number, level: number) {
  const puff = gain(ctx, out)
  draw(puff.gain, at, [
    [0, 0],
    [0.002, level],
    [0.022, 0],
  ])
  const lips = ctx.createBiquadFilter()
  lips.type = "bandpass"
  lips.frequency.value = 1300
  lips.Q.value = 0.8
  lips.connect(puff)
  noise(ctx, lips, at, at + 0.03)
}

const yapYap: Sound = (ctx, out, at) => {
  const voice = gain(ctx, out, 0.95)
  for (const [start, pitch] of [
    [0, 330],
    [0.21, 430],
  ]) {
    syllable(ctx, voice, at + start, {
      pitch,
      length: 0.15,
      vowel: "a",
      from: GLIDE,
      to: LIPS,
    })
    pop(ctx, voice, at + start + 0.165, 0.7)
  }
  return 0.42
}

/* ---------- The rest of the band ---------- */

/** Three short blasts and a long one. You know the one. */
const airhorn: Sound = (ctx, out, at) => {
  const bell = ctx.createBiquadFilter()
  bell.type = "peaking"
  bell.frequency.value = 1500
  bell.Q.value = 0.9
  bell.gain.value = 9
  const rolloff = ctx.createBiquadFilter()
  rolloff.type = "lowpass"
  rolloff.frequency.value = 5200
  bell.connect(rolloff)
  rolloff.connect(gain(ctx, out, 0.13))

  const blasts = [
    [0, 0.1],
    [0.14, 0.1],
    [0.28, 0.1],
    [0.42, 0.62],
  ]
  for (const [start, length] of blasts) {
    const horn = gain(ctx, bell)
    draw(horn.gain, at + start, [
      [0, 0],
      [0.008, 1],
      [length - 0.03, 0.92],
      [length, 0],
    ])
    for (const ratio of [1, 1.007, 1.26, 1.253, 0.5]) {
      const reed = osc(ctx, horn, "sawtooth", at + start, at + start + length)
      const note = 466 * ratio
      draw(reed.frequency, at + start, [
        [0, note * 0.86],
        [0.035, note],
        [length - 0.05, note],
        [length, note * 0.95],
      ])
    }
  }
  return 1.06
}

/** A ruler twanged off the edge of a desk. */
const boing: Sound = (ctx, out, at) => {
  const length = 0.95
  const spring = gain(ctx, out)
  spring.gain.setValueAtTime(0, at)
  spring.gain.linearRampToValueAtTime(0.9, at + 0.008)
  spring.gain.exponentialRampToValueAtTime(0.004, at + length)

  const mouth = ctx.createBiquadFilter()
  mouth.type = "bandpass"
  mouth.Q.value = 3.2
  mouth.connect(spring)
  const twang = osc(ctx, mouth, "sawtooth", at, at + length)
  const body = osc(ctx, gain(ctx, spring, 0.32), "sine", at, at + length)

  // The wobble starts fast and wide, then slows as the spring settles.
  const steps = 160
  const pitch = new Float32Array(steps)
  const tone = new Float32Array(steps)
  let phase = 0
  for (let i = 0; i < steps; i++) {
    const t = (i / (steps - 1)) * length
    phase += (17 - 9 * (t / length)) * 2 * Math.PI * (length / steps)
    const depth = Math.exp(-2.6 * t)
    pitch[i] = 128 + 60 * t + 46 * depth * Math.sin(phase)
    tone[i] = 900 + 820 * depth * Math.sin(phase - 0.6)
  }
  twang.frequency.setValueCurveAtTime(pitch, at, length)
  body.frequency.setValueCurveAtTime(pitch, at, length)
  mouth.frequency.setValueCurveAtTime(tone, at, length)
  return length
}

/** A bubble pops, and there was a coin inside. */
const popChime: Sound = (ctx, out, at) => {
  const bubble = gain(ctx, out)
  draw(bubble.gain, at, [
    [0, 0],
    [0.004, 0.8],
    [0.07, 0],
  ])
  const rise = osc(ctx, bubble, "sine", at, at + 0.08)
  rise.frequency.setValueAtTime(260, at)
  rise.frequency.exponentialRampToValueAtTime(1250, at + 0.06)

  const notes = [659.25, 830.61, 987.77, 1318.51]
  notes.forEach((note, i) => {
    const start = at + 0.075 + i * 0.062
    const ring = i === notes.length - 1 ? 0.42 : 0.16
    const chime = gain(ctx, out)
    chime.gain.setValueAtTime(0, start)
    chime.gain.linearRampToValueAtTime(0.34, start + 0.004)
    chime.gain.exponentialRampToValueAtTime(0.002, start + ring)
    osc(ctx, chime, "triangle", start, start + ring).frequency.value = note
    osc(
      ctx,
      gain(ctx, chime, 0.16),
      "square",
      start,
      start + ring
    ).frequency.value = note
    osc(
      ctx,
      gain(ctx, chime, 0.22),
      "sine",
      start,
      start + ring
    ).frequency.value = note * 2
  })
  return 0.7
}

/** All the way up, and all the way back down. */
const slideWhistle: Sound = (ctx, out, at) => {
  const length = 0.92
  const steps = 200
  const pitch = new Float32Array(steps)
  for (let i = 0; i < steps; i++) {
    const t = i / (steps - 1)
    const up = t < 0.46
    const x = up ? t / 0.46 : (t - 0.46) / 0.54
    const eased = up ? 1 - (1 - x) ** 2.2 : 1 - x ** 1.7
    const vibrato = 1 + 0.018 * Math.sin(t * length * 2 * Math.PI * 7.5)
    pitch[i] = 430 * (1720 / 430) ** eased * vibrato
  }
  const tube = gain(ctx, out)
  draw(tube.gain, at, [
    [0, 0],
    [0.03, 0.32],
    [length * 0.8, 0.28],
    [length, 0],
  ])
  const tone = osc(ctx, tube, "sine", at, at + length)
  const edge = osc(ctx, gain(ctx, tube, 0.14), "triangle", at, at + length)
  const air = ctx.createBiquadFilter()
  air.type = "bandpass"
  air.Q.value = 6
  air.connect(gain(ctx, tube, 0.5))
  noise(ctx, air, at, at + length)
  for (const param of [tone.frequency, edge.frequency, air.frequency]) {
    param.setValueCurveAtTime(pitch, at, length)
  }
  return length
}

export const YAPS: { word: string; sound: Sound }[] = [
  { word: "yap!", sound: yapYap },
  { word: "honk!", sound: airhorn },
  { word: "yappity!", sound: boing },
  { word: "blab!", sound: popChime },
  { word: "chatter!", sound: slideWhistle },
]

/** One squeaky syllable per syllable, so it has the rhythm of the real sentence. */
export function babble(text: string): { sound: Sound; seconds: number } {
  const beats: { start: number; vowel: Vowel; pitch: number }[] = []
  let t = 0
  const words = text.split(/\s+/)
  words.forEach((word, w) => {
    const vowels = word.toLowerCase().match(/[aeiouy]+/g) ?? ["e"]
    // Sentences drift down, and questions tip back up at the end.
    const fall = 1 - 0.16 * (w / words.length)
    const lift = word.endsWith("?") ? 1.3 : 1
    vowels.forEach((group, v) => {
      const letter = group[0] === "y" ? "i" : (group[0] as Vowel)
      const sway = 1 + 0.13 * Math.sin(w * 2.1 + v * 1.7)
      beats.push({ start: t, vowel: letter, pitch: 300 * fall * lift * sway })
      t += 0.098
    })
    t += /[.,?!]$/.test(word) ? 0.17 : 0.034
  })
  return {
    seconds: t,
    sound: (ctx, out, at) => {
      const voice = gain(ctx, out, 0.62)
      for (const { start, vowel, pitch } of beats) {
        syllable(ctx, voice, at + start, { pitch, vowel, length: 0.105 })
      }
      return t
    },
  }
}

/* ---------- Playback ---------- */

/** Everything runs through one limiter, so no click is ever a jump scare. */
export function speaker(ctx: Ctx) {
  const limiter = ctx.createDynamicsCompressor()
  limiter.threshold.value = -16
  limiter.knee.value = 8
  limiter.ratio.value = 10
  limiter.attack.value = 0.002
  limiter.release.value = 0.14
  limiter.connect(gain(ctx, ctx.destination, 0.55))
  return limiter
}

let context: AudioContext | undefined
let output: AudioNode | undefined
let playing: GainNode | undefined

/** The page's one audio output. Browsers only allow it from inside a click. */
export function audio(): { ctx: AudioContext; out: AudioNode } | null {
  try {
    context ??= new AudioContext()
    output ??= speaker(context)
    void context.resume()
    return { ctx: context, out: output }
  } catch {
    // No audio device or no Web Audio: everything still moves, quietly.
    return null
  }
}

/** Plays a sound now, fading out whatever was still going. Returns a stop function. */
export function play(sound: Sound): () => void {
  const output = audio()
  if (!output) return () => {}
  const { ctx, out } = output
  const hush = (node: GainNode) => {
    node.gain.setTargetAtTime(0, ctx.currentTime, 0.012)
    window.setTimeout(() => node.disconnect(), 200)
  }
  if (playing) hush(playing)
  const channel = gain(ctx, out, 1)
  playing = channel
  const seconds = sound(ctx, channel, ctx.currentTime + 0.01)
  const cleanup = window.setTimeout(
    () => {
      channel.disconnect()
      if (playing === channel) playing = undefined
    },
    seconds * 1000 + 400
  )
  return () => {
    window.clearTimeout(cleanup)
    if (playing === channel) playing = undefined
    hush(channel)
  }
}

let turn = 0

/** The next yap in line. Always starts on the actual yap. */
export function playYap() {
  const yap = YAPS[turn++ % YAPS.length]
  play(yap.sound)
  // Anyone who clicks this many times is ready.
  return turn % 12 === 0 ? "okay, get the app" : yap.word
}
