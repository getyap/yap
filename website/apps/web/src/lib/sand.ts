/* Turns text that is already on the page into sand. Each word is redrawn off screen in
   its own font, and every lit pixel becomes a grain that lifts off as the wind reaches
   it. The page keeps showing the real text ahead of the wind, so nothing goes soft
   before its time. */

type Grain = {
  x: number
  y: number
  /** When the wind gets to it, in ms from the start. */
  at: number
  life: number
  vx: number
  vy: number
  /** Where in the swirl it starts, so neighbours part ways. */
  phase: number
  size: number
  alpha: number
}

/** How long the wind takes to cross one phrase. */
export const WIND_MS = 520
const LIFE_MS = 720
const SAND = "232 185 143"

export type Pile = {
  node: HTMLElement
  /** When this phrase starts to go, in ms from the start. */
  at: number
}

function grainsOf({ node, at }: Pile, origin: DOMRect, scale: number) {
  const box = node.getBoundingClientRect()
  if (!box.width) return []
  const width = Math.ceil(box.width * scale)
  const height = Math.ceil(box.height * scale)
  const stencil = document.createElement("canvas")
  stencil.width = width
  stencil.height = height
  const ctx = stencil.getContext("2d", { willReadFrequently: true })
  if (!ctx) return []
  const style = getComputedStyle(node)
  ctx.scale(scale, scale)
  ctx.font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`
  ctx.letterSpacing = style.letterSpacing
  ctx.textBaseline = "middle"
  ctx.fillText(node.textContent ?? "", 0, box.height / 2)
  const { data } = ctx.getImageData(0, 0, width, height)

  // About one grain per CSS pixel, whatever the screen.
  const step = Math.max(1, Math.round(scale))
  const grains: Grain[] = []
  for (let y = 0; y < height; y += step) {
    for (let x = 0; x < width; x += step) {
      const ink = data[(y * width + x) * 4 + 3] / 255
      if (ink < 0.25) continue
      const loose = Math.random()
      grains.push({
        x: box.left - origin.left + x / scale,
        y: box.top - origin.top + y / scale,
        at: at + (x / width) * WIND_MS + loose * 70,
        life: LIFE_MS * (0.45 + 0.55 * Math.random()),
        vx: 16 + 74 * Math.random() ** 2,
        vy: -8 - 40 * Math.random() ** 2,
        phase: Math.random() * Math.PI * 2,
        size: 0.75 + Math.random() * 0.75,
        alpha: ink,
      })
    }
  }
  return grains
}

/**
 * Blows every pile away over `stage`. Returns a function that clears the air at once.
 * Each node gets `--edge`, how far across it the wind has come, for its own mask.
 */
export function blowAway(
  canvas: HTMLCanvasElement,
  stage: HTMLElement,
  piles: Pile[]
) {
  const ctx = canvas.getContext("2d")
  if (!ctx || !piles.length) return () => {}

  // Room for grains to drift out of the text on every side.
  const margin = 72
  const area = stage.getBoundingClientRect()
  const scale = Math.min(window.devicePixelRatio || 1, 2)
  const [width, height] = [area.width + margin * 2, area.height + margin * 2]
  canvas.width = Math.round(width * scale)
  canvas.height = Math.round(height * scale)
  Object.assign(canvas.style, {
    left: `${-margin}px`,
    top: `${-margin}px`,
    width: `${width}px`,
    height: `${height}px`,
  })
  const origin = new DOMRect(
    area.left - margin,
    area.top - margin,
    width,
    height
  )

  const grains = piles.flatMap((pile) => grainsOf(pile, origin, scale))
  const end = Math.max(0, ...grains.map((grain) => grain.at + grain.life))
  const started = performance.now()
  let frame = 0

  const tick = (now: number) => {
    const t = now - started
    for (const { node, at } of piles) {
      const swept = Math.min(1, Math.max(0, (t - at) / WIND_MS))
      node.style.setProperty("--edge", `${(swept * 107 - 7).toFixed(1)}%`)
    }
    ctx.setTransform(scale, 0, 0, scale, 0, 0)
    ctx.clearRect(0, 0, width, height)
    ctx.fillStyle = `rgb(${SAND})`
    for (const grain of grains) {
      const age = t - grain.at
      if (age < 0 || age > grain.life) continue
      const p = age / grain.life
      const s = age / 1000
      // Slow to lift, then carried, with a little curl on the way.
      const drift = p * p * (3 - 2 * p)
      const curl = Math.sin(grain.phase + s * 7) * 7 * drift
      const x = grain.x + grain.vx * drift + curl
      const y = grain.y + grain.vy * drift + curl * 0.6 + 14 * p * p
      ctx.globalAlpha = grain.alpha * (1 - p) ** 1.4
      const size = grain.size * (1 - 0.45 * p)
      ctx.fillRect(x, y, size, size)
    }
    if (t < end) frame = requestAnimationFrame(tick)
    else ctx.clearRect(0, 0, width, height)
  }
  frame = requestAnimationFrame(tick)

  return () => {
    cancelAnimationFrame(frame)
    ctx.setTransform(1, 0, 0, 1, 0, 0)
    ctx.clearRect(0, 0, canvas.width, canvas.height)
  }
}
