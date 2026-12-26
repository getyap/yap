import { expect, test, type Locator, type Page } from "@playwright/test"

declare global {
  interface Window {
    sounds: number
    geometry: Set<string>
  }
}

const problems: string[] = []

test.beforeEach(async ({ page }) => {
  problems.length = 0
  page.on("pageerror", (e) => problems.push(e.message))
  page.on("console", (message) => {
    if (message.type() === "error") problems.push(message.text())
  })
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

// Whatever a test did, the console stayed quiet.
test.afterEach(() => expect(problems).toEqual([]))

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
  await expect(install).toContainText("v0.9.0 · 2.9 MB · Release notes")
  await expect(macTab.locator("img")).toHaveAttribute(
    "src",
    "/logos/apple_dark.svg"
  )
  await expect(install.getByText("That's you")).toHaveCount(0)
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
  await expect(install).toContainText("v0.9.0 · 57.7 MB · Release notes")

  await page.keyboard.press("ArrowRight")
  await expect(linuxTab).toBeFocused()
  await expect(linuxTab).toHaveAttribute("aria-selected", "true")
  await expect(
    page.getByRole("link", { name: /Download \.tar\.gz/ })
  ).toHaveAttribute("href", /yap-v0\.9\.0-linux-x86_64\.tar\.gz$/)
  await expect(install).toContainText("v0.9.0 · 15.0 MB · Release notes")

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
  ".hero-dock",
  ".hero-windows",
  ".hero-bubble",
  ".yap-key",
  ".hero-hint",
]

test("the demo shadow stays steady while two apps overlap", async ({ page }) => {
  await page.goto("/")
  const stage = stageOf(page)
  const windows = stage.locator(".hero-windows")
  await expect(windows).toBeVisible()
  await page.evaluate(() => document.fonts.ready)
  const { x, y, width, height } = (await windows.boundingBox())!
  // Stay left of the floating microphone indicator.
  const shadow = () =>
    page.screenshot({
      clip: { x: x + 40, y: y + height + 10, width: width / 2, height: 16 },
    })
  const before = await shadow()
  await windows.evaluate((stack) => {
    // Freeze the overlap in the same render, before a slow test runner can miss it.
    const observer = new MutationObserver(() => {
      observer.disconnect()
      for (const animation of stack.getAnimations({ subtree: true })) {
        if (animation instanceof CSSTransition) {
          animation.pause()
          animation.currentTime = 125
        }
      }
    })
    observer.observe(stack, { subtree: true, attributeFilter: ["data-active"] })
  })
  await stage.getByRole("radio", { name: "Slack" }).click()
  await expect(windows.locator(".hero-window:visible")).toHaveCount(2)
  expect((await shadow()).equals(before)).toBe(true)
})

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
    // It's over too quickly to poll for, so write down everything the voice shows.
    await page.evaluate(() => {
      const seen = new Set<string>()
      Object.assign(window, { seen })
      const look = () => {
        for (const part of ["voice-bar", "voice-spinner"]) {
          if (document.querySelector(`.hero-pill .${part}`)) seen.add(part)
        }
      }
      // The demo may already be talking by itself.
      look()
      new MutationObserver(look).observe(
        document.querySelector(".hero-pill")!,
        {
          childList: true,
          subtree: true,
        }
      )
    })
    const pressed = Date.now()
    await stage.getByRole("button", { name: "Hold to yap" }).click()
    await expect(
      stage.locator('.hero-bubble > [data-shown="true"] .cut-on')
    ).toHaveText([...struck])
    await expect(stage.getByRole("status")).toHaveText(
      `Typed into ${app}: ${typed}`
    )
    expect(Date.now() - pressed, "snappy").toBeLessThan(2600)
    expect(
      await page.evaluate(() => [
        ...(window as unknown as { seen: Set<string> }).seen,
      ])
    ).toEqual(["voice-bar", "voice-spinner"])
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
  await page.waitForTimeout(2200)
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
      page.locator(".key, kbd").filter({ hasText: /right|meta/i })
    ).toHaveCount(0)
    await expect(page.locator('.key[data-key="Meta"] svg path')).toHaveCount(1)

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
    /** How far the row reaches past the words either side of it, in px. */
    over: number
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
            const box = row.getBoundingClientRect()
            const end = document.querySelector(".combo-end")!
            log.push({
              t: now,
              word: word.getBoundingClientRect().x - from,
              cap: new DOMMatrix(style.transform).m42,
              over: Math.max(
                word.getBoundingClientRect().right - box.left,
                box.right - end.getBoundingClientRect().left
              ),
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
    // Whole caps, and never on top of the words.
    expect(frame.over).toBeLessThan(0)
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

  // Nothing between a cap and the page may crop it, or its blur gets sliced.
  const croppers = await page
    .locator(".combo-row")
    .first()
    .evaluate((row) => {
      const found: string[] = []
      for (let n: Element | null = row; n && !n.matches(".hero-v2");) {
        const { overflow, maskImage, clipPath } = getComputedStyle(n)
        if (
          overflow !== "visible" ||
          maskImage !== "none" ||
          clipPath !== "none"
        )
          found.push(n.className)
        n = n.parentElement
      }
      return found
    })
  expect(croppers).toEqual([])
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
  await expect(flow.getByRole("radio")).toHaveCount(6)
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

test("cleanup edits in place, and only claims what the model does", async ({
  page,
}) => {
  await page.goto("/")
  const section = page.locator("#cleanup")
  const rows = section.locator("ul > li")
  await expect(rows).toHaveCount(CLEANUP.length)
  await section.locator("ul").scrollIntoViewIfNeeded()
  const cleanup = section.getByRole("switch", { name: "Cleanup" })
  await expect(cleanup).toBeChecked()

  const gaps = (row: Locator) =>
    row.locator("[data-live] .cleanup-gap").evaluateAll((nodes) =>
      nodes.map((gap) => ({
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
      // One sentence per row: the same one, before and after.
      await expect(row.locator("[data-live]")).toHaveCount(1)
    }
    await settle(section)
    for (const row of await rows.all()) {
      for (const { gone, width } of await gaps(row)) {
        if (gone === "true") expect(width).toBeLessThan(0.5)
        else expect(width).toBeGreaterThan(4)
      }
    }
  }

  await check(true)
  await expect(section.getByText("9 words quietly binned.")).toBeVisible()
  const { height } = (await section.boundingBox())!

  await cleanup.click()
  await check(false)
  await expect(section.getByText("So… Tuesday?")).toHaveCSS("opacity", "1")
  // One button for the whole section, and nothing to replay while cleanup is off.
  const replay = section.getByRole("button", { name: /Replay/ })
  await expect(replay).toHaveCount(1)
  await expect(replay).toBeDisabled()

  await cleanup.press("Space")
  await check(true)
  await replay.click()
  for (const [i, [said]] of CLEANUP.entries()) {
    await expect(rows.nth(i).getByText(/^Yap types:/)).toHaveText(
      `Yap types: ${said}`
    )
  }
  await check(true)
  expect((await section.boundingBox())!.height).toBeCloseTo(height, 1)
})

test("the words you took back turn to sand, and the air clears after", async ({
  page,
}) => {
  await page.goto("/")
  await page.evaluate(() => document.fonts.ready)
  const section = page.locator("#cleanup")
  await section.locator("ul").scrollIntoViewIfNeeded()
  const replay = section.getByRole("button", { name: /Replay/ })
  // It tidies itself up once as you arrive. Let that gust die down first.
  await expect(replay).toBeDisabled()
  await expect(replay).toBeEnabled()
  await page.waitForTimeout(2400)
  /** Grains in the air on each frame, until it has been clear for a while. */
  const flight = page.evaluate(
    () =>
      new Promise<number[]>((resolve) => {
        const canvas =
          document.querySelector<HTMLCanvasElement>(".cleanup-sand")!
        const counts: number[] = []
        const from = performance.now()
        const tick = () => {
          const { width, height } = canvas
          const { data } = canvas
            .getContext("2d")!
            .getImageData(0, 0, width, height)
          let lit = 0
          for (let i = 3; i < data.length; i += 16) if (data[i]) lit++
          counts.push(lit)
          if (performance.now() - from < 4200) requestAnimationFrame(tick)
          else resolve(counts)
        }
        tick()
      })
  )
  await replay.click()
  const counts = await flight
  expect(Math.max(...counts)).toBeGreaterThan(300)
  expect(counts[0]).toBe(0)
  expect(counts.at(-1)).toBe(0)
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

  const airpods = card("Your AirPods stay in stereo")
  // It's the Bluetooth mic that costs you the music, not the AirPods.
  await expect(airpods).toContainText(/AirPods mic drops your music.*\(HFP\)/)
  await airpods.getByRole("radio", { name: "AirPods mic" }).click()
  await expect(airpods.getByRole("status")).toHaveText(/call quality/)
  await airpods.getByRole("radio", { name: "Mac's mic" }).click()
  await expect(airpods.getByRole("status")).toHaveText(/full stereo/)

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
    await expect(
      spacing.locator('.swap > [data-shown="true"]').first()
    ).toHaveText(sentence)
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
  const played = history.locator(".clip-played")
  await expect(played).toBeVisible()
  // It fills as it plays, instead of flipping halfway.
  const uncovered = () =>
    played.evaluate((node) => {
      const [, right] =
        getComputedStyle(node).clipPath.match(/inset\(0px ([\d.]+)%/)!
      return 100 - Number(right)
    })
  const early = await uncovered()
  await expect.poll(uncovered, { intervals: [60] }).toBeGreaterThan(early)
  expect(early).toBeLessThan(60)
  await expect(history.getByRole("button", { name: /^Stop/ })).toHaveCount(0)
  await expect(history.locator(".clip-played")).toHaveCount(0)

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

  // However a hold ends, the key comes up: a click, letting go somewhere else, the
  // system taking the pointer away, another window, or Tab.
  await talk.click()
  await expect(talk).not.toHaveAttribute("data-down", "true", { timeout: 300 })
  for (const letGo of [
    async () => {
      await page.mouse.move(4, 4)
      await page.mouse.up()
    },
    () => page.evaluate(() => window.dispatchEvent(new Event("pointercancel"))),
    () => page.evaluate(() => window.dispatchEvent(new Event("blur"))),
  ]) {
    await talk.hover()
    await page.mouse.down()
    await expect(talk).toHaveAttribute("data-down", "true")
    await letGo()
    await expect(talk).not.toHaveAttribute("data-down", "true", {
      timeout: 300,
    })
    await page.mouse.up()
    await expect(volume).toHaveValue("73")
  }
  await talk.focus()
  await page.keyboard.down("Space")
  await expect(talk).toHaveAttribute("data-down", "true")
  await page.keyboard.press("Tab")
  await expect(talk).not.toHaveAttribute("data-down", "true")
  await page.keyboard.up("Space")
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
  const macHeight = (await models.boundingBox())!.height

  // Pull the plug, and whoever is on this computer takes over.
  const wifi = models.getByRole("switch", { name: "Wi-Fi" })
  await wifi.click()
  await expect(models.getByRole("status")).toHaveText(
    /Apple Speech: Steps in for you\. Nothing to download/
  )
  // Or whoever you'd rather have.
  await models.getByRole("radio", { name: "Parakeet Unified" }).click()
  await expect(models.getByRole("status")).toHaveText(
    /Parakeet Unified: Steps in for you, once it's downloaded/
  )
  await models.getByRole("tab", { name: "Windows" }).click()
  await expect(models.getByRole("status")).toHaveText(
    /Parakeet Ultra: Steps in/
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

for (const width of [320, 375, 768, 1440]) {
  test(`switching systems or models never scrolls the page at ${width}px`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 850 })
    await page.goto("/")
    await page.evaluate(() => document.fonts.ready)
    for (const id of ["models", "install"]) {
      const section = page.locator(`#${id}`)
      await section
        .getByRole("tablist")
        .evaluate((node) =>
          node.scrollIntoView({ block: "center", behavior: "instant" })
        )
      await page.waitForTimeout(700)
      const place = () =>
        section.getByRole("tablist").evaluate((node) => ({
          scroll: Math.round(scrollY),
          top: Math.round(node.getBoundingClientRect().top),
          page: document.body.scrollHeight,
          rows: [
            ...new Set(
              [...document.querySelectorAll<HTMLElement>("[data-model-row]")]
                .map((row) => row.offsetHeight)
                .filter(Boolean)
            ),
          ],
        }))
      const before = await place()
      expect(before.rows).toHaveLength(1)
      for (const name of ["macOS", "Windows", "Linux", "macOS"]) {
        // By hand, because Playwright's own click may scroll.
        const box = (await section.getByRole("tab", { name }).boundingBox())!
        await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2)
        await page.waitForTimeout(250)
        expect(await place(), `${id}: ${name}`).toEqual(before)
      }
    }
    const models = page.locator("#models")
    const pick = models.getByRole("radio", { name: "Parakeet Ultra" })
    await pick.scrollIntoViewIfNeeded()
    const scroll = await page.evaluate(() => scrollY)
    await pick.click()
    await expect(pick).toBeChecked()
    await page.keyboard.press("ArrowUp")
    await expect(
      models.getByRole("radio", { name: "Parakeet Unified" })
    ).toBeChecked()
    expect(await page.evaluate(() => scrollY)).toBe(scroll)
  })
}

test("every model shows who made it", async ({ page }) => {
  await page.goto("/")
  const models = page.locator("#models")
  await models.getByRole("tab", { name: "macOS" }).click()
  for (const [name, logo] of [
    ["Cohere Transcribe 2.0 Nano", "cohere"],
    ["Parakeet Unified", "nvidia"],
    ["Parakeet Ultra", "nvidia"],
    ["Apple Speech", "apple_dark"],
  ]) {
    const mark = models
      .getByRole("listitem")
      .filter({ hasText: name })
      .locator("img")
      .first()
    await expect(mark).toHaveAttribute("src", `/logos/${logo}.svg`)
    expect(
      await mark.evaluate((img: HTMLImageElement) => img.decode().then(() => 1))
    ).toBe(1)
  }
  for (const badge of ["Recommended", "Offline-ready"]) {
    await expect(
      models.locator('[data-slot="badge"]', { hasText: badge }).first()
    ).toHaveCSS(
      "color",
      /^(oklch\(0\.871 0\.15 154\.449\)|rgb\(123, 241, 168\))$/
    )
  }
})

/* ---------- Benchmarks ---------- */

/* Every published reading, typed out by hand rather than imported. A label that drifts
   from its source fails here. */
type Rows = [name: string, label: string][]
const CHARTS: Record<string, Rows> = {
  "Download size": [
    ["Yap", "2.8 MB"],
    ["Superwhisper", "37.7 MB"],
    ["Hex (Rust)", "49.8 MB"],
    ["MacWhisper", "177.8 MB"],
    ["Wispr Flow", "335.0 MB"],
  ],
  "Installed size": [
    ["Yap", "6.2 MB"],
    ["Superwhisper", "89.8 MB"],
    ["Hex (Rust)", "123.1 MB"],
    ["MacWhisper", "300.3 MB"],
    ["Wispr Flow", "653.1 MB"],
  ],
  "Idle memory": [
    ["Yap", "6.7 MB"],
    ["Superwhisper", "36.7 MB"],
    ["MacWhisper", "55.6 MB"],
    ["Hex (Rust)", "68.2 MB"],
    ["Wispr Flow", "855.2 MB"],
  ],
  "Idle CPU": [
    ["Yap", "0.0%"],
    ["Hex (Rust)", "0.47%"],
    ["Superwhisper", "1.86%"],
    ["MacWhisper", "2.13%"],
    ["Wispr Flow", "8.37%"],
  ],
}
const PLATFORMS = ["macOS", "Windows", "Linux"]

const chart = (page: Page, title: string) =>
  page.locator(`#benchmarks svg[aria-label^="${title}. "]`)

async function checkChart(page: Page, title: string, rows: Rows) {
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
  const values = rows.map(([, label]) => parseFloat(label.replace(",", "")))
  const top = values.indexOf(Math.max(...values))
  expect(bars).toHaveLength(rows.length)
  for (const [i, bar] of bars.entries()) {
    const expected = (bars[top].width * values[i]) / values[top]
    expect(Math.abs(bar.width - expected), title).toBeLessThan(1)
    // Green means Yap, and only Yap.
    expect(bar.fill === "var(--yap)", `${title}: ${rows[i][0]}`).toBe(
      rows[i][0] === "Yap"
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

for (const width of [320, 375, 768, 1440]) {
  test(`all four benchmarks are linear and labelled at ${width}px`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 844 })
    await page.goto("/")
    await page.evaluate(() => document.fonts.ready)
    const section = page.locator("#benchmarks")
    await expect(section.locator("svg.recharts-surface")).toHaveCount(4)
    for (const [title, rows] of Object.entries(CHARTS)) {
      await checkChart(page, title, rows)
    }
    // Two by two once there's room for it.
    const lefts = await section
      .locator("svg.recharts-surface")
      .evaluateAll((all) => all.map((svg) => svg.getBoundingClientRect().x))
    expect(new Set(lefts).size).toBe(width >= 1024 ? 2 : 1)
  })
}

test("benchmarks are about one Mac, and stay that way", async ({ page }) => {
  await page.goto("/")
  const section = page.locator("#benchmarks")
  await expect(section.locator("svg.recharts-surface")).toHaveCount(4)
  await expect(section.getByRole("tab")).toHaveCount(0)
  await page.locator("#models").getByRole("tab", { name: "Windows" }).click()
  await checkChart(page, "Idle memory", CHARTS["Idle memory"])
  for (const fact of [
    "Apple M4, 16 GB of RAM",
    "Wispr Flow was signed in",
    "the build after v0.9.0, launched with no window opened",
    "Its installed size is v0.9.0's",
    "25 and 26 December 2026",
    "Hex (Rust) is anomalyco/hex v3.9.1",
    "Optional local speech models aren't counted",
  ]) {
    await expect(section).toContainText(fact)
  }
  await expect(section).not.toContainText(/threads|Windows|Linux|Handy/)
  // Hex never appears without saying which one.
  expect((await section.textContent())!.match(/Hex(?! \(Rust\))/g)).toBeNull()
})

test("benchmark tooltips answer to the mouse and the keyboard", async ({
  page,
}) => {
  await page.goto("/")
  const svg = chart(page, "Idle memory")
  await svg.scrollIntoViewIfNeeded()
  await settle(svg)
  await svg.locator(".recharts-bar-rectangle").nth(4).hover()
  const tooltip = (name: string) =>
    page.locator(".recharts-tooltip-wrapper:visible", { hasText: name })
  await expect(tooltip("Wispr Flow")).toContainText("855.2 MB")
  await expect(tooltip("Wispr Flow")).toContainText("128× Yap")
  await expect(tooltip("Wispr Flow")).toContainText("13 processes")
  await page.mouse.move(0, 0)

  await svg.focus()
  for (const [key, name, value] of [
    ["ArrowDown", "Superwhisper", "36.7 MB"],
    ["ArrowRight", "MacWhisper", "55.6 MB"],
    ["ArrowDown", "Hex (Rust)", "68.2 MB"],
    ["ArrowUp", "MacWhisper", "55.6 MB"],
  ]) {
    await page.keyboard.press(key)
    await expect(tooltip(name)).toContainText(value)
  }
})

/* ---------- Layout and motion preferences ---------- */

for (const width of [320, 375, 768, 1440]) {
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
                row.querySelector("[data-model-text]")!.getBoundingClientRect()
                  .height >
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
  await expect(
    page.locator('#cleanup [data-live] .cleanup-gap[data-gone="true"]')
  ).toHaveCount(5)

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
