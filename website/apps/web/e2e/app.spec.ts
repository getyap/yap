import { expect, test, type Locator, type Page } from "@playwright/test"

declare global {
  interface Window {
    sounds: number
    geometry: Set<string>
  }
}

test.beforeEach(async ({ page }) => {
  await page.route("**/*", (route) => {
    const url = new URL(route.request().url())
    if (url.hostname === "127.0.0.1" || url.hostname === "localhost") {
      return route.continue()
    }
    return route.abort()
  })
  // Counts everything that reaches the speakers. Music mixed offline doesn't.
  await page.addInitScript(() => {
    window.sounds = 0
    for (const node of [AudioScheduledSourceNode, AudioBufferSourceNode]) {
      const start = node.prototype.start
      node.prototype.start = function (...args: [number?]) {
        if (this.context instanceof AudioContext) window.sounds++
        return start.apply(this, args)
      }
    }
  })
})

const sounds = (page: Page) => page.evaluate(() => window.sounds)

/** Lets every finite animation inside finish, so what's measured is what stays. */
const settle = (locator: Locator) =>
  locator.evaluate(async (node) => {
    const finite = node
      .getAnimations({ subtree: true })
      .filter((a) => a.effect?.getComputedTiming().endTime !== Infinity)
    await Promise.all(finite.map((a) => a.finished.catch(() => {})))
  })

/** Records the box of each selector on every frame. One entry means nothing moved. */
const watchLayout = (page: Page, selectors: string[]) =>
  page.evaluate((selectors) => {
    window.geometry = new Set()
    const tick = () => {
      window.geometry.add(
        selectors
          .map((selector) => {
            const box = document
              .querySelector(selector)!
              .getBoundingClientRect()
            return [box.x, box.y + scrollY, box.width, box.height]
              .map((n) => n.toFixed(1))
              .join()
          })
          .join(" ")
      )
      requestAnimationFrame(tick)
    }
    tick()
  }, selectors)
const layouts = (page: Page) => page.evaluate(() => [...window.geometry])

test("renders the hero and accessible platform tabs", async ({ page }) => {
  const errors: string[] = []
  page.on("pageerror", (e) => errors.push(e.message))

  await page.goto("/")
  await expect(
    page.getByRole("link", { name: "Skip to content" })
  ).toHaveAttribute("href", "#main-content")
  await expect(
    page.getByRole("heading", { level: 1, name: "Just yap.", exact: true })
  ).toBeVisible()

  // Accessible @ui-sdk/react/tabs platform switcher (ARIA wiring + keyboard navigation)
  const install = page.locator("#install")
  const macTab = install.getByRole("tab", { name: "macOS" })
  const winTab = install.getByRole("tab", { name: "Windows" })
  const linuxTab = install.getByRole("tab", { name: "Linux" })

  await macTab.click()
  await expect(
    page.getByRole("link", { name: /Download \.dmg/ })
  ).toHaveAttribute("href", /v0\.9\.0\/yap-v0\.9\.0\.dmg$/)
  await expect(install).toContainText(
    "v0.9.0 · 2.9 MB · 34.6 MB of memory at idle"
  )
  await expect(macTab).toHaveAttribute("aria-selected", "true")
  await expect(macTab).toHaveAttribute("tabindex", "0")
  await expect(winTab).toHaveAttribute("tabindex", "-1")

  // Keyboard ArrowRight switches from macOS -> Windows -> Linux
  await macTab.focus()
  await page.keyboard.press("ArrowRight")
  await expect(winTab).toBeFocused()
  await expect(winTab).toHaveAttribute("aria-selected", "true")
  await expect(
    page.getByRole("link", { name: /Download installer/ })
  ).toHaveAttribute("href", /v0\.9\.0\/yap-v0\.9\.0-windows-x64-setup\.exe$/)
  await expect(install).toContainText(
    "v0.9.0 · 57.7 MB · 18.4 MB of memory at idle"
  )

  await page.keyboard.press("ArrowRight")
  await expect(linuxTab).toBeFocused()
  await expect(linuxTab).toHaveAttribute("aria-selected", "true")
  await expect(
    page.getByRole("link", { name: /Download \.tar\.gz/ })
  ).toHaveAttribute("href", /yap-v0\.9\.0-linux-x86_64\.tar\.gz$/)
  await expect(install).toContainText(
    "v0.9.0 · 15.0 MB · 24.5 MB of memory at idle"
  )

  const panelId = await linuxTab.getAttribute("aria-controls")
  expect(panelId).toBeTruthy()
  const activePanel = page.locator(`#${panelId}`)
  await expect(activePanel).toBeVisible()
  await expect(activePanel).toHaveAttribute("role", "tabpanel")
  const linuxTabId = await linuxTab.getAttribute("id")
  await expect(activePanel).toHaveAttribute("aria-labelledby", linuxTabId!)

  await page
    .getByRole("button", { name: "Copy one-line install command" })
    .click()

  expect(errors).toEqual([])
})

test("sections appear in order and every link reaches one", async ({
  page,
}) => {
  await page.goto("/")
  expect(
    await page
      .locator("main section[id]")
      .evaluateAll((sections) => sections.map((section) => section.id))
  ).toEqual([
    "use-cases",
    "hud",
    "cleanup",
    "models",
    "benchmarks",
    "features",
    "install",
  ])

  const primary = page.getByRole("navigation", { name: "Primary" })
  await expect(primary.locator('a[href^="#"]')).toHaveCount(5)
  const footer = page.getByRole("contentinfo")
  const around = footer.getByRole("navigation", { name: "Look around" })
  await expect(around.getByRole("link")).toHaveText([
    "Use cases",
    "How it feels",
    "Cleanup",
    "Models",
    "Benchmarks",
    "Voice to words",
    "Install",
  ])
  for (const nav of [primary, around]) {
    for (const link of await nav.locator('a[href^="#"]').all()) {
      await expect(
        page.locator((await link.getAttribute("href"))!)
      ).toHaveCount(1)
    }
  }

  const home = footer.getByRole("navigation", { name: "Take it home" })
  for (const [name, href] of [
    ["macOS .dmg", /yap-v0\.9\.0\.dmg$/],
    ["Windows installer", /yap-v0\.9\.0-windows-x64-setup\.exe$/],
    ["Linux .tar.gz", /yap-v0\.9\.0-linux-x86_64\.tar\.gz$/],
  ] as const) {
    await expect(home.getByRole("link", { name })).toHaveAttribute("href", href)
  }
  await expect(
    footer.getByRole("navigation", { name: "Open source" }).getByRole("link")
  ).toHaveText(["GitHub", "v0.9.0 release", "Platform parity", "MIT License"])

  // The header follows along.
  await page
    .locator("#models")
    .evaluate((node) => node.scrollIntoView({ behavior: "instant" }))
  await expect(primary.getByRole("link", { name: "Models" })).toHaveAttribute(
    "aria-current",
    "location"
  )
  await expect(primary.locator("[aria-current]")).toHaveCount(1)
})

test("the copy talks about people, not internals", async ({ page }) => {
  await page.goto("/")
  await page
    .locator("#benchmarks svg.recharts-surface")
    .first()
    .waitFor({ state: "attached" })
  const copy = await page.evaluate(() => {
    const body = document.body.cloneNode(true) as HTMLElement
    // The one technical section is allowed to be technical.
    body.querySelector("#benchmarks")!.remove()
    const spoken = [...body.querySelectorAll("*")].flatMap((node) =>
      ["aria-label", "alt", "title", "placeholder"].map(
        (name) => node.getAttribute(name) ?? ""
      )
    )
    return [body.textContent, ...spoken].join("\n")
  })
  expect(copy).toContain("Never lose your train of thought.")
  expect(
    copy.match(
      /\b(HUD|pills?|daemon|ONNX|Core ML|INT8|WinUI|Electron|AppKit|Win32|Kirigami|UI Automation|AT-SPI2?)\b/gi
    )
  ).toBeNull()
  expect(copy).not.toMatch(/[┌┐└┘│▼]/)
})

/* ---------- Sound ---------- */

test("“yap.” yaps back, five different ways, and never moves the page", async ({
  page,
}) => {
  const audioFiles: string[] = []
  page.on("request", (request) => {
    if (/\.(mp3|wav|ogg|m4a|webm)\b/.test(request.url())) {
      audioFiles.push(request.url())
    }
  })
  await page.goto("/")
  await page.evaluate(() => document.fonts.ready)
  const heading = page.getByRole("heading", { level: 1 })
  const yap = heading.getByRole("button", { name: "yap." })
  await expect(yap).toHaveAccessibleDescription("Plays a silly sound")

  // Looking is free.
  await yap.hover()
  expect(await sounds(page)).toBe(0)

  await watchLayout(page, [
    "h1",
    ".hero-description",
    ".hero-v2 [data-cta]",
    ".hero-stage",
  ])
  let heard = 0
  for (const word of ["yap!", "honk!", "yappity!", "blab!", "chatter!"]) {
    await yap.click()
    await expect(page.locator(".yap-sticker").last()).toHaveText(word)
    const now = await sounds(page)
    expect(now, `${word} makes a sound`).toBeGreaterThan(heard)
    heard = now
  }
  // Around it goes, and the flying words never leak into the heading.
  await yap.focus()
  await page.keyboard.press("Enter")
  await expect(page.locator(".yap-sticker").last()).toHaveText("yap!")
  await expect(heading).toHaveAccessibleName("Just yap.")

  await expect(page.locator(".yap-sticker")).toHaveCount(0)
  expect(await layouts(page)).toHaveLength(1)
  expect(audioFiles).toEqual([])
  await expect(page.locator("audio, video")).toHaveCount(0)
})

test("mashing “yap.” squashes it and throws words apart", async ({ page }) => {
  await page.goto("/")
  await page.evaluate(() => document.fonts.ready)
  const flight = page.evaluate(
    () =>
      new Promise<{ ratios: number[]; landed: Record<string, number> }>(
        (resolve) => {
          const body = document.querySelector(".hero-yap .yap-word-body")!
          const ratios: number[] = []
          const landed: Record<string, number> = {}
          const from = performance.now()
          const tick = () => {
            const [x, y = x] = getComputedStyle(body)
              .scale.split(" ")
              .map(Number)
            if (!Number.isNaN(x)) ratios.push(y / x)
            // Where each word was last seen, so a slow machine can't miss one.
            for (const sticker of document.querySelectorAll(".yap-sticker")) {
              const box = sticker.getBoundingClientRect()
              landed[sticker.textContent!] = box.x + box.width / 2
            }
            if (performance.now() - from < 3200) requestAnimationFrame(tick)
            else resolve({ ratios, landed })
          }
          tick()
        }
      )
  )
  for (let i = 0; i < 3; i++) await page.locator(".hero-yap").click()
  const { ratios, landed } = await flight
  expect(Object.keys(landed)).toEqual(["yap!", "honk!", "yappity!"])
  const centers = Object.values(landed)
  for (const [i, a] of centers.entries()) {
    for (const b of centers.slice(i + 1)) {
      expect(Math.abs(a - b)).toBeGreaterThan(60)
    }
  }
  expect(Math.min(...ratios), "squash").toBeLessThan(0.85)
  expect(Math.max(...ratios), "stretch").toBeGreaterThan(1.05)
  // Back to a plain word, not a slightly squashed one.
  expect(
    await page
      .locator(".hero-yap .yap-word-body")
      .evaluate((node) => (node as HTMLElement).style.scale)
  ).toMatch(/^(1( 1)?)?$/)
})

test("nothing on the page makes a sound until it's asked to", async ({
  page,
}) => {
  await page.goto("/")
  const height = await page.evaluate(() => document.body.scrollHeight)
  for (let y = 0; y < height; y += 700) {
    await page.evaluate((y) => scrollTo({ top: y, behavior: "instant" }), y)
    await page.waitForTimeout(60)
  }
  expect(await sounds(page)).toBe(0)

  const mark = page.getByRole("button", { name: /^just yap\./ })
  await mark.click()
  await expect(page.locator(".footer-mark .yap-sticker")).toHaveText("yap!")
  expect(await sounds(page)).toBeGreaterThan(0)
})

/* ---------- Hero demo ---------- */

const stageOf = (page: Page) => page.getByRole("group", { name: "Try Yap" })
const HERO_BOXES = [
  ".hero-v2 [data-cta]",
  ".hero-stage",
  ".hero-apps",
  ".hero-windows",
  ".hero-bubble",
  ".yap-key",
  ".hero-hint",
]

/* The corrections are the cleanup model's own output, from Tests/cleanup.tsv,
   crates/yap-core/src/cleanup/mod.rs and #cleanup. */
for (const [app, struck, typed] of [
  ["Notes", ["12, sorry, like"], "We need 15 boxes."],
  ["Slack", ["five minutes, no, like"], "Give me ten minutes."],
  [
    "Claude Code",
    [],
    "Fix the login bug, add a test, and please don't touch anything else.",
  ],
] as const) {
  test(`a tap dictates into ${app} without moving anything`, async ({
    page,
  }) => {
    await page.goto("/")
    await page.evaluate(() => document.fonts.ready)
    const stage = stageOf(page)
    await stage.getByRole("radio", { name: app }).click()
    await watchLayout(page, HERO_BOXES)
    await stage.getByRole("button", { name: "Hold to yap" }).click()

    await expect(stage.locator(".hero-pill .voice-bar").first()).toBeVisible()
    await expect(stage.locator(".hero-pill .voice-spinner")).toBeVisible({
      timeout: 9000,
    })
    await expect(
      stage.locator('.hero-bubble > [data-shown="true"] .cut-on')
    ).toHaveText([...struck])
    await expect(stage.getByRole("status")).toHaveText(
      `Typed into ${app}: ${typed}`
    )
    await expect(
      stage.locator('.hero-window[data-active="true"] .just-landed')
    ).toHaveText(typed)
    await expect(stage.locator(".hero-pill")).toBeEmpty()
    expect(await layouts(page)).toHaveLength(1)
  })
}

test("holding the key listens until you let go, by mouse or keyboard", async ({
  page,
}) => {
  await page.goto("/")
  const stage = stageOf(page)
  const key = stage.getByRole("button", { name: "Hold to yap" })
  await stage.getByRole("radio", { name: "Slack" }).click()
  await key.hover()
  await page.mouse.down()
  await expect(key).toHaveAttribute("data-down", "true")
  await expect(key).toHaveAttribute("data-live", "true")
  const words = stage.locator('.hero-bubble > [data-shown="true"] .said-word')
  await expect(
    stage.locator('.hero-bubble > [data-shown="true"] .said-word-on')
  ).toHaveCount(await words.count(), { timeout: 9000 })
  // Every word is out, but the key is still down, so it's still listening.
  await page.waitForTimeout(700)
  await expect(stage.locator(".hero-pill .voice-spinner")).toHaveCount(0)
  await page.mouse.up()
  await expect(stage.getByRole("status")).toHaveText(
    "Typed into Slack: Give me ten minutes."
  )

  const scroll = await page.evaluate(() => scrollY)
  await key.focus()
  await page.keyboard.down("Space")
  await expect(key).toHaveAttribute("data-down", "true")
  await page.waitForTimeout(450)
  await page.keyboard.up("Space")
  await expect(key).not.toHaveAttribute("data-down", "true")
  await expect(stage.getByRole("status")).toHaveText(
    "Typed into Slack: The cat fell asleep on my keyboard, so I'm saying this."
  )
  expect(await page.evaluate(() => scrollY)).toBe(scroll)
})

test("the demo plays itself, presses its own key and waits while you look", async ({
  page,
}) => {
  await page.goto("/")
  const stage = stageOf(page)
  const key = stage.getByRole("button", { name: "Hold to yap" })
  await expect(key).toHaveAttribute("data-down", "true")
  await stage.hover({ position: { x: 20, y: 200 } })
  const landed = stage.locator('.hero-window[data-active="true"] .just-landed')
  await expect(landed).toHaveText("We need 15 boxes.", { timeout: 9000 })
  await page.waitForTimeout(3200)
  await expect(key).not.toHaveAttribute("data-down", "true")
  await page.mouse.move(2, 2)
  await expect(key).toHaveAttribute("data-down", "true", { timeout: 9000 })
  // Nobody asked for an announcement.
  await expect(stage.getByRole("status")).toBeEmpty()
})

for (const width of [320, 390, 1024, 1440]) {
  test(`the hero stays in place at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 960 })
    await page.addInitScript(
      (agent) => {
        Object.defineProperty(navigator, "userAgent", { value: agent })
      },
      width < 600 ? "iPhone" : "Windows NT 10.0"
    )
    await page.goto("/")
    await page.evaluate(() => document.fonts.ready)
    await watchLayout(page, [".hero-description", ".combo", ...HERO_BOXES])

    const rows = page.locator(".combo-row")
    const widths = await rows.evaluateAll((items) =>
      items.map((row) => row.clientWidth)
    )
    // Check every adjacent pair, including the wrap back to the first row.
    for (const [i, width] of widths.entries()) {
      expect(Math.abs(width - widths[(i + 1) % widths.length])).toBeGreaterThan(
        20
      )
    }
    const keyWidth = (key: string) =>
      page
        .locator(`.key[data-key="${key}"]`)
        .first()
        .evaluate((el) => el.clientWidth)
    expect(await keyWidth("Space")).toBeGreaterThan(await keyWidth("Shift"))
    expect(await keyWidth("Shift")).toBeGreaterThan(await keyWidth("command"))
    expect(await keyWidth("command")).toBeGreaterThan(await keyWidth("Ctrl"))
    await expect(
      page.locator(".key, kbd").filter({ hasText: /right/i })
    ).toHaveCount(0)

    const start = page.locator(".combo-start")
    const initialX = (await start.boundingBox())!.x
    const current = page.locator(".combo-row[data-current]")
    await expect(current.locator(".key")).toHaveCount(1)
    await expect(current.locator(".key")).toHaveCount(2)
    await expect(
      page.locator('.hero-window[data-active="true"] .just-landed')
    ).toBeVisible({ timeout: 9000 })
    expect((await start.boundingBox())!.x).toBeLessThan(initialX - 10)

    const stage = stageOf(page)
    for (const app of ["Slack", /Claude/, "Notes"]) {
      await stage.getByRole("radio", { name: app }).click()
      await page.waitForTimeout(320)
      const window = stage.locator('.hero-window[data-active="true"]')
      await expect(window).toHaveCSS("opacity", "1")
      await expect(stage.locator(".hero-window:visible")).toHaveCount(1)
    }
    expect(await layouts(page)).toHaveLength(1)
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth)
    ).toBe(width)
  })
}

for (const width of [320, 768, 1440]) {
  test(`a full tour of all nine dictations shifts nothing at ${width}px`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 960 })
    await page.addInitScript(() => {
      const shifts: string[] = []
      Object.assign(window, { shifts })
      new PerformanceObserver((list) => {
        for (const entry of list.getEntries() as (PerformanceEntry & {
          value: number
          sources: { node: Node | null }[]
        })[]) {
          for (const { node } of entry.sources) {
            shifts.push(`${entry.value} ${node?.textContent?.slice(0, 30)}`)
          }
        }
      }).observe({ type: "layout-shift", buffered: true })
    })
    // Same demo, on fast-forward.
    await page.clock.install()
    await page.goto("/")
    await page.evaluate(() => document.fonts.ready)
    const stage = stageOf(page)
    const typed = new Set<string>()
    await expect
      .poll(
        async () => {
          await page.clock.runFor(400)
          const landed = stage.locator(
            '.hero-window[data-active="true"] .just-landed'
          )
          if (await landed.count()) {
            typed.add((await landed.textContent()) ?? "")
          }
          return typed.size
        },
        { intervals: [20], timeout: 25_000 }
      )
      .toBe(9)
    expect(
      await page.evaluate(
        () => (window as unknown as { shifts: string[] }).shifts
      )
    ).toEqual([])
  })
}

test("the shortcut swap runs on one quick spring, blurred only while it's fast", async ({
  page,
}) => {
  await page.goto("/")
  type Frame = {
    t: number
    word: number
    cap: number
    blur: [number, number]
    filter: string
  }
  const frames = await page.evaluate(
    () =>
      new Promise<Frame[]>((resolve) => {
        const word = document.querySelector(".combo-start")!
        const lens = document.querySelector<SVGFEGaussianBlurElement>(
          "#key-motion-blur feGaussianBlur"
        )!
        const log: Frame[] = []
        const from = word.getBoundingClientRect().x
        const tick = (now: number) => {
          const row = document.querySelector(".combo-row[data-enter]")
          if (row) {
            const style = getComputedStyle(row)
            log.push({
              t: now,
              word: word.getBoundingClientRect().x - from,
              cap: new DOMMatrix(style.transform).m42,
              blur: [lens.stdDeviationX.baseVal, lens.stdDeviationY.baseVal],
              filter: style.filter,
            })
            if (now - log[0].t > 700) return resolve(log)
          }
          requestAnimationFrame(tick)
        }
        requestAnimationFrame(tick)
      })
  )
  const travel = frames.at(-1)!.word
  expect(Math.abs(travel)).toBeGreaterThan(20)
  expect(frames.at(-1)!.cap).toBe(0)
  for (const frame of frames) {
    // Same progress for both, on every frame.
    expect(Math.abs(frame.word / travel - (1 + frame.cap / 48))).toBeLessThan(
      0.02
    )
    if (frame.t - frames[0].t > 400) {
      expect(Math.abs(frame.cap)).toBeLessThan(0.5)
    }
    // The sides of the caps never blur, and a filter with nothing to do comes off.
    expect(frame.blur[0]).toBe(0)
    expect(frame.filter === "none").toBe(frame.blur[1] === 0)
  }
  const peak = Math.max(...frames.map((frame) => frame.blur[1]))
  expect(peak).toBeGreaterThanOrEqual(1.8)
  expect(peak).toBeLessThanOrEqual(2.6)
  // Sharp again before it has even finished settling.
  const last = frames.findLast((frame) => frame.blur[1] > 0)!
  expect(last.t - frames[0].t).toBeLessThan(260)
  expect(frames.at(-1)!.blur).toEqual([0, 0])
})

/* ---------- Everything you can poke ---------- */

test("use cases rest on finished text and say it again on request", async ({
  page,
}) => {
  await page.goto("/")
  const cards = page.locator("#use-cases li")
  await expect(cards).toHaveCount(4)
  // Nobody has scrolled there yet, and none of them is a blank box.
  await expect(page.locator('#use-cases li[data-landed="true"]')).toHaveCount(4)

  // The first one plays as soon as you get there. The rest follow as they appear.
  await cards.first().scrollIntoViewIfNeeded()
  await expect(cards.first()).toHaveAttribute("data-landed", "false")
  for (const card of await cards.all()) {
    await card.scrollIntoViewIfNeeded()
    await expect(
      card.getByRole("button", { name: /^Say it again/ })
    ).toBeEnabled()
    await expect(card).toHaveAttribute("data-landed", "true")
    const { height } = (await card.boundingBox())!
    await card.getByRole("button", { name: /^Say it again/ }).click()
    await expect(card.locator(".voice-bar").first()).toBeVisible()
    await expect(card).toHaveAttribute("data-landed", "false")
    await expect(card).toHaveAttribute("data-landed", "true")
    expect((await card.boundingBox())!.height).toBeCloseTo(height, 1)
  }
})

test("every moment in the flow shows what Yap would show", async ({ page }) => {
  await page.goto("/")
  const flow = page.locator("#hud")
  await expect(
    flow.getByRole("heading", { name: "Never lose your train of thought." })
  ).toBeVisible()
  await flow.locator(".flow").scrollIntoViewIfNeeded()
  const pick = (name: string) => flow.getByRole("radio", { name }).click()
  const { height } = (await flow.boundingBox())!

  await pick("Quick thought")
  await expect(
    flow.getByRole("group", { name: "Listening while you hold the key" })
  ).toBeVisible()

  // Cancel a ramble, change your mind, and it still gets typed.
  await pick("Big ramble")
  await flow.getByRole("button", { name: "Cancel recording" }).click()
  await expect(flow.getByText("Cancelled", { exact: true })).toBeVisible()
  await flow.getByRole("button", { name: "Try again" }).click()
  await expect(flow.getByRole("group", { name: "Typing it up" })).toBeVisible()
  await expect(flow.locator(".just-landed")).toHaveText(
    "can we move dinner to eight? I found a place with a dessert trolley."
  )

  await pick("Big ramble")
  await flow.getByRole("button", { name: "Finish and type it" }).click()
  await expect(flow.locator(".just-landed")).toBeVisible()

  await pick("No text box")
  const card = flow.getByRole("group", { name: "Your words, ready to copy" })
  await card.getByRole("button", { name: "Copy", exact: true }).click()
  await expect(card.getByRole("button", { name: "Copied" })).toBeVisible()
  await card.getByRole("button", { name: "Dismiss card" }).click()
  await expect(card).toHaveCount(0)

  await pick("New mic")
  await expect(flow.getByText(/^Using .+ Microphone$/)).toBeVisible()

  // A lost connection looks different from a change of heart, and is just as fixable.
  await pick("Second chance")
  await expect(
    flow.getByRole("group", { name: /^Lost the connection/ })
  ).toBeVisible()
  await expect(flow.getByText("Cancelled", { exact: true })).toHaveCount(0)
  await flow.getByRole("button", { name: "Try again" }).click()
  await expect(flow.locator(".just-landed")).toBeVisible()
  expect((await flow.boundingBox())!.height).toBeCloseTo(height, 1)
})

test("the flow tour moves on by itself and pauses while you look", async ({
  page,
}) => {
  await page.goto("/")
  const flow = page.locator(".flow")
  await flow.evaluate((node) => node.scrollIntoView({ block: "center" }))
  const checked = flow.getByRole("radio", { checked: true })
  await expect(checked).toContainText("Quick thought")
  await expect(checked).toContainText("Big ramble", { timeout: 9000 })
  await flow.hover()
  await expect(flow.locator(".flow-clock")).toHaveCSS(
    "animation-play-state",
    "paused"
  )
})

/* CleanupTagger v3.1's real output. It leaves some corrections alone, so a made-up
   pair would be a lie. */
const CLEANUP = [
  [
    "Let's meet on Tuesday, sorry, Wednesday.",
    "Let's meet on Wednesday.",
    ["Tuesday, sorry,"],
  ],
  [
    "Hey, can we meet tomorrow at 5 pm? No, 6 pm.",
    "Hey, can we meet tomorrow at 6 pm.",
    ["5 pm? No,"],
  ],
  [
    "Um, deploy to staging, actually no, production.",
    "Deploy to production.",
    ["Um,", "staging, actually no,"],
  ],
  [
    "Keep --port 8080 and --port 9090.",
    "Keep --port 8080 and --port 9090.",
    [],
  ],
] as const

test("cleanup turns on and off, and only claims what the model does", async ({
  page,
}) => {
  await page.goto("/")
  const section = page.locator("#cleanup")
  const rows = section.locator("ul > li")
  await expect(rows).toHaveCount(CLEANUP.length)
  await section.locator("ul").scrollIntoViewIfNeeded()
  const cleanup = section.getByRole("switch", { name: "Cleanup" })
  await expect(cleanup).toBeChecked()

  const visibleWidth = (row: Locator) =>
    row.locator(".cleanup-gap").evaluateAll((gaps) =>
      gaps.map((gap) => ({
        gone: (gap as HTMLElement).dataset.gone,
        width: gap.getBoundingClientRect().width,
      }))
    )
  const check = async (on: boolean) => {
    for (const [i, [said, pasted, cuts]] of CLEANUP.entries()) {
      const row = rows.nth(i)
      await expect(row.locator("p").first()).toHaveText(`You say: ${said}`)
      await expect(row.locator("del")).toHaveText([...cuts])
      await expect(row.getByText(/^Yap types:/)).toHaveText(
        `Yap types: ${on ? pasted : said}`
      )
    }
    await settle(section)
    for (const row of await rows.all()) {
      for (const { gone, width } of await visibleWidth(row)) {
        if (gone === "true") expect(width).toBeLessThan(0.5)
        else expect(width).toBeGreaterThan(4)
      }
    }
  }

  await check(true)
  await expect(section.getByText("9 words quietly binned")).toBeVisible()
  const { height } = (await section.boundingBox())!

  await cleanup.click()
  await check(false)
  await expect(section.getByText("So… Tuesday?")).toHaveCSS("opacity", "1")
  await expect(
    section.getByRole("button", { name: /^Replay/ }).first()
  ).toBeDisabled()

  await cleanup.press("Space")
  await check(true)

  const replay = section.getByRole("button", {
    name: "Replay: Let's meet on Wednesday.",
  })
  await replay.click()
  await expect(rows.first().getByText(/^Yap types:/)).toHaveText(
    "Yap types: Let's meet on Tuesday, sorry, Wednesday."
  )
  await check(true)
  expect((await section.boundingBox())!.height).toBeCloseTo(height, 1)
})

test("cleanup never moves the rows around it, however they wrap", async ({
  page,
}) => {
  // The words close up in place at every width, so turning it on and off is steady.
  await page.emulateMedia({ reducedMotion: "reduce" })
  await page.goto("/")
  await page.evaluate(() => document.fonts.ready)
  const section = page.locator("#cleanup")
  const cleanup = section.getByRole("switch", { name: "Cleanup" })
  const heights = () =>
    section
      .locator("ul > li")
      .evaluateAll((rows) =>
        rows.map((row) => row.getBoundingClientRect().height)
      )
  for (const width of [320, 360, 390, 560, 768, 1024, 1280]) {
    await page.setViewportSize({ width, height: 900 })
    await expect(cleanup).toBeChecked()
    const on = await heights()
    await cleanup.click()
    await expect(cleanup).not.toBeChecked()
    expect(await heights(), `${width}px`).toEqual(on)
    await cleanup.click()
  }
})

test("the six superpowers do what they say", async ({ page }) => {
  await page.goto("/")
  const powers = page.locator("#features")
  await expect(powers.getByRole("heading", { level: 3 })).toHaveCount(6)
  const card = (name: string) =>
    powers.getByRole("listitem").filter({
      has: page.getByRole("heading", { name }),
    })

  const airpods = card("Your AirPods keep sounding gorgeous")
  await airpods.getByRole("radio", { name: "AirPods mic" }).click()
  await expect(airpods.getByRole("status")).toHaveText(/Call mode/)
  await airpods.getByRole("radio", { name: "Laptop mic" }).click()
  await expect(airpods.getByRole("status")).toHaveText(/Full stereo/)

  const clipboard = card("Your clipboard? Right where you left it.")
  const paste = clipboard.getByRole("button", { name: /^Paste/ })
  await expect(paste).toBeDisabled()
  await clipboard.getByRole("button", { name: "Yap a message" }).click()
  await expect(clipboard).toContainText("You have to see this right now.")
  await paste.click()
  // The link comes out of the paste, and it's still in the clipboard after.
  await expect(clipboard.getByText("example.com/cat-hats")).toHaveCount(2)
  await expect(clipboard).toContainText("still there")

  const spacing = card("It joins the sentence you're in")
  for (const [spot, sentence, why] of [
    ["at the start", /That ramen place is open late\./, /Capital T/],
    ["after", /next door to that ramen place if I could\./, /Small t/],
    ["in the brackets", /idea \(that ramen place\), anyone/, /No stray spaces/],
  ] as const) {
    const button = spacing.getByRole("button", { name: `Put it ${spot}` })
    // The one already filled has no gap left to click.
    if (await button.count()) await button.click()
    await expect(spacing.locator("p:not([aria-hidden])").nth(2)).toHaveText(
      sentence
    )
    await expect(spacing.getByRole("status")).toHaveText(why)
  }

  const history = card("Everything you said, on the record")
  const search = history.getByRole("searchbox")
  await expect(history.getByRole("listitem")).toHaveCount(4)
  for (const [typo, word] of [
    ["karoke", "karaoke"],
    ["definitly", "definitely"],
    ["brocoli", "broccoli"],
  ]) {
    await history.getByRole("button", { name: typo }).click()
    await expect(search).toHaveValue(typo)
    await expect(history.getByRole("listitem")).toHaveCount(2)
    for (const found of await history.getByRole("listitem").all()) {
      await expect(found).toContainText(word)
      expect((await found.locator("mark").allTextContents()).join("")).toBe(
        typo
      )
    }
  }
  await search.fill("taxes")
  await expect(history).toContainText("Are you sure you said that out loud?")
  await history.getByRole("button", { name: "Clear search" }).click()
  await expect(history.getByRole("listitem")).toHaveCount(4)
  expect(await sounds(page)).toBe(0)
  await history.getByRole("button", { name: /^Play: The cabin/ }).click()
  expect(await sounds(page)).toBeGreaterThan(0)
  await expect(
    history.getByRole("button", { name: /^Stop: The cabin/ })
  ).toBeVisible()
  await expect(history.getByRole("button", { name: /^Stop/ })).toHaveCount(0)

  const updates = card("Updates without the ceremony")
  await updates.getByRole("button", { name: "Update to v0.9.0" }).click()
  await expect(updates.getByRole("status")).toHaveText(
    "v0.9.0, and that was it"
  )
})

test("the music mutes while you talk and comes back where it was", async ({
  page,
}) => {
  await page.goto("/")
  const powers = page.locator("#features")
  const music = powers.getByRole("listitem").filter({
    has: page.getByRole("heading", { name: "The music takes a breath" }),
  })
  await music.scrollIntoViewIfNeeded()
  const volume = music.getByRole("slider", { name: "Music volume" })
  await volume.focus()
  for (let i = 0; i < 5; i++) await page.keyboard.press("ArrowRight")
  await expect(volume).toHaveValue("73")

  const talk = music.getByRole("button", { name: "Hold to talk" })
  await talk.hover()
  await page.mouse.down()
  await expect(volume).toHaveValue("0")
  await expect(talk).toHaveAttribute("data-live", "true")
  await page.mouse.up()
  await expect(volume).toHaveValue("73")

  // Both sound cards share one player, and it stops when you leave.
  expect(await sounds(page)).toBe(0)
  await music.getByRole("button", { name: "Hear it" }).click()
  await expect.poll(() => sounds(page)).toBeGreaterThan(0)
  await expect(powers.getByRole("button", { name: "Hush" })).toHaveCount(2)
  await page.evaluate(() => scrollTo({ top: 0, behavior: "instant" }))
  await expect(powers.getByRole("button", { name: "Hear it" })).toHaveCount(2)
})

test("platform choice carries across flow, models and install", async ({
  page,
}) => {
  await page.goto("/")
  const flow = page.locator("#hud")
  const models = page.locator("#models")
  const install = page.locator("#install")

  await models.getByRole("tab", { name: "macOS" }).click()
  await expect(models.getByRole("listitem")).toHaveCount(6)
  await expect(models.getByText("Apple Speech", { exact: true })).toHaveCount(2)
  const macHeight = (await models.boundingBox())!.height

  // Pull the plug, and whoever is on this computer takes over.
  const wifi = models.getByRole("switch", { name: "Wi-Fi" })
  await wifi.click()
  await expect(models.getByRole("status")).toHaveText(/Apple Speech steps in/)
  await models.getByRole("tab", { name: "Windows" }).click()
  await expect(models.getByRole("status")).toHaveText(
    /any model you've downloaded/
  )
  await wifi.click()
  await expect(models.getByRole("status")).toHaveText(/Yap Cloud is listening/)

  await expect(models.getByRole("listitem")).toHaveCount(4)
  await expect(models.getByText("Parakeet TDT v2")).toBeVisible()
  await expect(install.getByRole("tab", { name: "Windows" })).toHaveAttribute(
    "aria-selected",
    "true"
  )
  // Switching from Install must not move the page under the pointer.
  expect((await models.boundingBox())!.height).toBeCloseTo(macHeight, 1)

  await install.getByRole("tab", { name: "Linux" }).click()
  await expect(models.getByRole("tab", { name: "Linux" })).toHaveAttribute(
    "aria-selected",
    "true"
  )

  await flow.getByRole("radio", { name: "New mic" }).click()
  const flowHeight = (await flow.boundingBox())!.height
  for (const [platform, mic] of [
    ["macOS", "Using MacBook Pro Microphone"],
    ["Windows", "Using Shure MV7 USB Microphone"],
    ["Linux", "Using USB Condenser Microphone"],
  ]) {
    await models.getByRole("tab", { name: platform }).click()
    await flow.getByRole("radio", { name: "New mic" }).click()
    await expect(flow.getByText(mic)).toBeVisible()
    expect((await flow.boundingBox())!.height).toBeCloseTo(flowHeight, 1)
  }
})

/* ---------- Benchmarks ---------- */

/* Every published reading, typed out from the live runs of 25 December 2026 rather
   than imported. A label that drifts from its source fails here. */
type Rows = [name: string, label: string][]
const BENCHES: Record<string, { charts: Record<string, Rows>; vitals: Rows }> =
  {
    macOS: {
      charts: {
        "Download size": [
          ["Yap", "2.9 MB"],
          ["Superwhisper", "37.7 MB"],
          ["Hex", "49.8 MB"],
          ["MacWhisper", "177.8 MB"],
          ["Wispr Flow", "335.0 MB"],
        ],
        "Installed size": [
          ["Yap", "6.2 MB"],
          ["Superwhisper", "89.8 MB"],
          ["Hex", "123.1 MB"],
          ["MacWhisper", "300.3 MB"],
          ["Wispr Flow", "653.1 MB"],
        ],
        "Idle memory": [
          ["Yap", "34.6 MB"],
          ["Superwhisper", "36.7 MB"],
          ["MacWhisper", "55.6 MB"],
          ["Hex", "68.2 MB"],
          ["Wispr Flow", "855.2 MB"],
        ],
        "Idle CPU": [
          ["Yap", "0.13%"],
          ["Hex", "0.47%"],
          ["Superwhisper", "1.86%"],
          ["MacWhisper", "2.13%"],
          ["Wispr Flow", "8.37%"],
        ],
      },
      vitals: [
        ["Yap", "5 threads1 process"],
        ["Superwhisper", "7 threads1 process"],
        ["MacWhisper", "8 threads1 process"],
        ["Hex", "28 threads1 process"],
        ["Wispr Flow", "218 threads13 processes"],
      ],
    },
    Windows: {
      charts: {
        "Idle memory": [
          ["Yap", "2.3 MB"],
          ["Handy", "74.4 MB"],
          ["Hex", "125.8 MB"],
        ],
        "Idle working set": [
          ["Yap", "18.4 MB"],
          ["Hex", "216.5 MB"],
          ["Handy", "366.3 MB"],
        ],
        "Background threads": [
          ["Yap", "13"],
          ["Hex", "58"],
          ["Handy", "172"],
        ],
        "Installer download": [
          ["Handy", "17.2 MB"],
          ["Hex", "35.0 MB"],
          ["Yap", "57.7 MB"],
        ],
      },
      vitals: [
        ["Yap", "13 threads1 process"],
        ["Hex", "58 threads1 process"],
        ["Handy", "172 threads8 processes"],
      ],
    },
    Linux: {
      charts: {
        "Download size": [
          ["Yap", "15.0 MB"],
          ["Handy", "113.2 MB"],
          ["Hex", "151.3 MB"],
          ["Wispr Flow", "316.6 MB"],
        ],
        "Installed size": [
          ["Yap", "38.9 MB"],
          ["Hex", "151.3 MB"],
          ["Handy", "353.6 MB"],
          ["Wispr Flow", "642.2 MB"],
        ],
        "Idle memory": [
          ["Yap", "24.5 MB"],
          ["Hex", "162.4 MB"],
          ["Handy", "349.4 MB"],
          ["Wispr Flow", "1,125.5 MB"],
        ],
        "Background threads": [
          ["Yap", "5"],
          ["Hex", "49"],
          ["Handy", "67"],
          ["Wispr Flow", "223"],
        ],
      },
      vitals: [
        ["Yap", "5 threads2 processes"],
        ["Hex", "49 threads1 process"],
        ["Handy", "67 threads4 processes"],
        ["Wispr Flow", "223 threads19 processes"],
      ],
    },
  }
/* The v0.9.0 release gate, one column per system. */
const GATE: Record<string, Rows> = {
  "Release to paste": [
    ["macOS", "101 ms"],
    ["Windows", "38 ms"],
    ["Linux", "105 ms"],
  ],
  "10 seconds of saved audio": [
    ["macOS", "35 KB"],
    ["Windows", "81 KB"],
    ["Linux", "81 KB"],
  ],
}
const PLATFORMS = Object.keys(BENCHES)

const chart = (page: Page, title: string) =>
  page.locator(`#benchmarks svg[aria-label^="${title}. "]`)

async function checkChart(
  page: Page,
  title: string,
  rows: Rows,
  columns = false
) {
  const svg = chart(page, title)
  await expect(svg, title).toHaveAttribute(
    "aria-label",
    `${title}. ${rows.map((row) => row.join(": ")).join(", ")}.`
  )
  await expect(svg.locator("[data-bar-label]")).toHaveText(
    rows.map(([, label]) => label)
  )
  await settle(svg)

  const { bars, boxes, frame } = await svg.evaluate((node) => {
    const box = (el: Element) => el.getBoundingClientRect().toJSON()
    return {
      bars: [...node.querySelectorAll(".recharts-bar-rectangle path")].map(
        (path) => ({ ...box(path), fill: path.getAttribute("fill") })
      ) as (DOMRect & { fill: string })[],
      boxes: [...node.querySelectorAll("text")].map(box) as DOMRect[],
      frame: box(node) as DOMRect,
    }
  })

  // Length is proportional to the value from zero: no log, no index.
  const size = (bar: DOMRect) => (columns ? bar.height : bar.width)
  const values = rows.map(([, label]) => parseFloat(label.replace(",", "")))
  const top = values.indexOf(Math.max(...values))
  expect(bars).toHaveLength(rows.length)
  for (const [i, bar] of bars.entries()) {
    const expected = (size(bars[top]) * values[i]) / values[top]
    expect(Math.abs(size(bar) - expected), title).toBeLessThan(1)
    // Teal means Yap, and only Yap.
    expect(bar.fill === "var(--yap)", `${title}: ${rows[i][0]}`).toBe(
      columns || rows[i][0] === "Yap"
    )
  }

  // Nothing is clipped by the SVG, wraps, or runs into a neighbour.
  for (const [i, a] of boxes.entries()) {
    expect(a.left, title).toBeGreaterThanOrEqual(frame.left - 0.5)
    expect(a.right, title).toBeLessThanOrEqual(frame.right + 0.5)
    expect(a.height, title).toBeLessThan(20)
    for (const b of boxes.slice(i + 1)) {
      const apart =
        a.right <= b.left ||
        b.right <= a.left ||
        a.bottom <= b.top + 1 ||
        b.bottom <= a.top + 1
      expect(apart, `${title}: labels overlap`).toBe(true)
    }
  }
}

for (const width of [320, 390, 768, 1280]) {
  test(`every benchmark on all three systems is linear and labelled at ${width}px`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 844 })
    await page.goto("/")
    await page.evaluate(() => document.fonts.ready)
    const section = page.locator("#benchmarks")
    const heights = new Set<string>()

    for (const platform of PLATFORMS) {
      const { charts, vitals } = BENCHES[platform]
      await section.getByRole("tab", { name: platform }).click()
      await expect(section.locator("svg.recharts-surface")).toHaveCount(6)
      for (const [title, rows] of Object.entries(charts)) {
        await checkChart(page, title, rows)
      }
      const strip = section.locator(`[data-bench-notes]:visible li`)
      await expect(strip).toHaveText(vitals.map((row) => row.join("")))
      heights.add((await section.boundingBox())!.height.toFixed(1))
    }
    for (const [title, rows] of Object.entries(GATE)) {
      await checkChart(page, title, rows, true)
    }
    // Comparing systems never moves what's below.
    expect(heights.size).toBe(1)
  })
}

test("benchmarks follow the page until you look around in them", async ({
  page,
}) => {
  await page.goto("/")
  const bench = page.locator("#benchmarks")
  const models = page.locator("#models")
  const selected = (section: Locator, name: string) =>
    expect(section.getByRole("tab", { name })).toHaveAttribute(
      "aria-selected",
      "true"
    )

  await models.getByRole("tab", { name: "Windows" }).click()
  await selected(bench, "Windows")
  await expect(bench).toContainText("Handy wins this one")

  await bench.getByRole("tab", { name: "Linux" }).click()
  await selected(bench, "Linux")
  await selected(models, "Windows")
  await models.getByRole("tab", { name: "macOS" }).click()
  await selected(bench, "Linux")
})

test("benchmark tooltips answer to the mouse and the keyboard", async ({
  page,
}) => {
  await page.goto("/")
  const section = page.locator("#benchmarks")
  await section.getByRole("tab", { name: "Linux" }).click()
  const svg = chart(page, "Idle memory")
  await svg.scrollIntoViewIfNeeded()
  await settle(svg)
  await svg.locator(".recharts-bar-rectangle").nth(3).hover()
  const tooltip = (name: string) =>
    page.locator(".recharts-tooltip-wrapper:visible", { hasText: name })
  await expect(tooltip("Wispr Flow")).toContainText("1,125.5 MB")
  await expect(tooltip("Wispr Flow")).toContainText("46× Yap")
  await expect(tooltip("Wispr Flow")).toContainText(
    "19 processes, 2,002.4 MB RSS"
  )
  await page.mouse.move(0, 0)

  await svg.focus()
  for (const [key, name, value] of [
    ["ArrowDown", "Hex", "162.4 MB"],
    ["ArrowRight", "Handy", "349.4 MB"],
    ["ArrowUp", "Hex", "162.4 MB"],
  ]) {
    await page.keyboard.press(key)
    await expect(tooltip(name)).toContainText(value)
  }

  const table = page.getByRole("table", { name: /v0\.9\.0 measurements/ })
  await expect(
    table.getByRole("row", { name: "Idle wakeups 0/s 0/s 0/s" })
  ).toBeVisible()
})

test("benchmarks say how they were measured, including where Yap loses", async ({
  page,
}) => {
  await page.goto("/")
  const section = page.locator("#benchmarks")
  const notes = section.locator("[data-bench-notes]:visible")
  for (const [platform, facts] of [
    ["macOS", ["Apple M4, 16 GB of RAM", "Wispr Flow was signed in"]],
    [
      "Windows",
      [
        "Yap is the biggest install here: 243.5 MB",
        "93.3 MB for Handy and 141.3 MB for Hex",
        "WinUI 3",
        "18.4 MB and 0% CPU",
        "Wispr Flow's 6.2 MB web installer needs an interactive sign-in",
      ],
    ],
    ["Linux", ["Arch Linux x86_64, KDE on Wayland", "smaps_rollup"]],
  ] as const) {
    await section.getByRole("tab", { name: platform }).click()
    for (const fact of [
      ...facts,
      "25 December 2026",
      "anomalyco/hex v3.9.1",
      "Optional local speech models aren't counted",
    ]) {
      await expect(notes).toContainText(fact)
    }
    // Readings from the v0.6.0 run, and from the older CI table, are retired.
    await expect(section).not.toContainText(
      /v0\.6\.0|616\.3|872\.5|871 MB|15\.7%|78\.5×|68 MB|43 MB/
    )
  }
})

/* ---------- Layout and motion preferences ---------- */

for (const width of [320, 390, 768, 1280]) {
  test(`nothing overflows or gets cut off at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 844 })
    await page.goto("/")
    await page.evaluate(() => document.fonts.ready)
    const fits = async (where: string) => {
      expect(
        await page.evaluate(() => document.documentElement.scrollWidth),
        where
      ).toBe(width)
      const cut = await page
        .locator("main *, footer *, header *")
        .evaluateAll((nodes, max) => {
          const range = document.createRange()
          /** Content in the flow that sticks out of its own box. Touch targets that
              reach past a small button on purpose aren't content. */
          const spills = (node: Element) => {
            const { right } = node.getBoundingClientRect()
            return [...node.childNodes].some((child) => {
              if (child instanceof Element) {
                return (
                  getComputedStyle(child).position !== "absolute" &&
                  !child.matches(".app-caret") &&
                  child.getBoundingClientRect().right > right + 1
                )
              }
              range.selectNode(child)
              return range.getBoundingClientRect().right > right + 1
            })
          }
          return (
            nodes
              // These bleed or shorten on purpose.
              .filter(
                (node) =>
                  !node.closest(
                    "h1, svg, .sr-only, caption, code, input, .truncate, .flow-ticker, .cleanup-gap, .combo, .footer-mark, .recharts-tooltip-wrapper, .hero-window[data-active=false]"
                  )
              )
              .filter((node) => {
                const box = node.getBoundingClientRect()
                return box.width > 0 && (box.right > max + 0.5 || spills(node))
              })
              .map(
                (node) =>
                  `${node.tagName}.${node.getAttribute("class")?.split(" ")[0]} ${node.textContent?.slice(0, 40)}`
              )
          )
        }, width)
      expect(cut, where).toEqual([])
    }

    for (const platform of PLATFORMS) {
      await page.locator("#models").getByRole("tab", { name: platform }).click()
      await fits(platform)
      // Rows have a fixed height, so wrapped text could spill into the next one.
      const spilled = await page
        .locator("[data-model-row]")
        .evaluateAll((rows) =>
          rows
            .filter(
              (row) =>
                row.firstElementChild!.getBoundingClientRect().height >
                row.getBoundingClientRect().height - 4
            )
            .map((row) => row.textContent)
        )
      expect(spilled).toEqual([])
    }

    const flow = page.locator("#hud")
    for (const moment of await flow.getByRole("radio").all()) {
      await moment.click()
      await fits((await moment.textContent())!)
    }
    // The saved dictations live in a list of one height, however they wrap.
    const list = page.locator("#features ul ul")
    expect(
      await list.evaluate((node) => node.scrollHeight - node.clientHeight)
    ).toBeLessThanOrEqual(0)
  })
}

test("respects prefers-reduced-motion", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" })
  await page.goto("/")
  await expect(page.locator(".combo-row").first()).toHaveCSS("opacity", "1")

  // The hero rests on a finished dictation, and nothing on the page is moving.
  const stage = stageOf(page)
  await expect(stage.locator('.hero-window[data-active="true"]')).toContainText(
    "We need 15 boxes."
  )
  await expect(
    stage.locator('.hero-bubble > [data-shown="true"] .cut-on')
  ).toHaveCSS("background-size", "100% 2px")
  await page.waitForTimeout(3300)
  await expect(page.locator(".combo-row").first()).toHaveAttribute(
    "data-current",
    "true"
  )
  expect(await page.evaluate(() => document.getAnimations().length)).toBe(0)
  for (const section of await page.locator(".reveal").all()) {
    await expect(section).toHaveCSS("opacity", "1")
  }
  await expect(page.locator('#use-cases li[data-landed="true"]')).toHaveCount(4)
  await expect(page.locator(".cleanup-line").first()).toHaveCSS(
    "background-size",
    "100% 1.5px"
  )

  // Asking still gets an answer: a sound, a word that holds still, and a dictation.
  await page.locator(".hero-yap").click()
  await expect(page.locator(".yap-sticker")).toHaveText("yap!")
  expect(await sounds(page)).toBeGreaterThan(0)
  await expect(page.locator(".hero-yap .yap-word-body")).toHaveCSS(
    "scale",
    "none"
  )
  await stage.getByRole("button", { name: "Hold to yap" }).click()
  await expect(stage.getByRole("status")).toHaveText(
    "Typed into Notes: Ask Priya to bring the karaoke machine.",
    { timeout: 9000 }
  )
  await expect(
    page.getByRole("heading", { name: "Tiny next to the rest." })
  ).toBeVisible()
})
