import { expect, test } from "@playwright/test"

test.beforeEach(async ({ page }) => {
  await page.route("**/*", (route) => {
    const url = new URL(route.request().url())
    if (url.hostname === "127.0.0.1" || url.hostname === "localhost") {
      return route.continue()
    }
    return route.abort()
  })
})

test("renders hero, interactive HUD states, benchmarks, and accessible platform tabs", async ({
  page,
}) => {
  const errors: string[] = []
  page.on("pageerror", (e) => errors.push(e.message))

  await page.goto("/")
  await expect(
    page.getByRole("link", { name: "Skip to content" })
  ).toHaveAttribute("href", "#main-content")

  await expect(
    page.getByRole("heading", {
      level: 1,
      name: "Just yap.",
    })
  ).toBeVisible()

  // Switch interactive HUD states
  await page.getByRole("radio", { name: "Copy card" }).click()
  await expect(page.getByRole("group", { name: "Copy card HUD" })).toBeVisible()
  await expect(
    page.getByText("No text field focused — copy instead")
  ).toBeVisible()
  await page.getByRole("button", { name: "Copy", exact: true }).click()
  await expect(page.getByRole("button", { name: "Copied" })).toBeVisible()

  await page.getByRole("radio", { name: "Mic switched" }).click()
  await expect(
    page.locator("#hud").getByText(/^Using .+ Microphone$/)
  ).toBeVisible()

  // Benchmarks interactive charts + a11y checks
  await expect(page.getByText("112×", { exact: true }).first()).toBeVisible()
  await expect(
    page.getByText("616.3 MB", { exact: true }).first()
  ).toBeVisible()
  await expect(
    page.locator("#benchmarks").getByText("24 MB", { exact: true }).first()
  ).toBeVisible()
  await page.getByRole("radio", { name: "Log scale" }).click()
  await expect(page.getByText("Logarithmic (0.1% – 100%)")).toBeVisible()

  // Ensure no phantom focusable SVG <g> elements exist inside role="img"
  const phantomSvgFocusables = await page
    .locator('#benchmarks svg[role="img"] [tabindex]')
    .count()
  expect(phantomSvgFocusables).toBe(0)

  const memBtn = page.getByRole("button", { name: /Memory 36×/i })
  await memBtn.click()
  await expect(memBtn).toHaveAttribute("aria-pressed", "true")
  await expect(page.getByText("Saves 847 MB RAM")).toBeVisible()

  // Accessible @ui-sdk/react/tabs platform switcher (ARIA wiring + keyboard navigation)
  const install = page.locator("#install")
  const macTab = install.getByRole("tab", { name: "macOS" })
  const winTab = install.getByRole("tab", { name: "Windows" })
  const linuxTab = install.getByRole("tab", { name: "Linux" })

  await macTab.click()
  await expect(
    page.getByRole("link", { name: /Download \.dmg/ })
  ).toHaveAttribute("href", /v0\.9\.0\/yap-v0\.9\.0\.dmg$/)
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

  await page.keyboard.press("ArrowRight")
  await expect(linuxTab).toBeFocused()
  await expect(linuxTab).toHaveAttribute("aria-selected", "true")
  await expect(
    page.getByRole("link", { name: /Download \.tar\.gz/ })
  ).toHaveAttribute("href", /yap-v0\.9\.0-linux-x86_64\.tar\.gz$/)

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

test("sections appear in order and header links reach them", async ({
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
  const targets = await page
    .getByRole("navigation", { name: "Primary" })
    .locator('a[href^="#"]')
    .evaluateAll((links) => links.map((link) => link.getAttribute("href")!))
  expect(targets).toHaveLength(5)
  for (const target of targets) {
    await expect(page.locator(target)).toHaveCount(1)
  }

  await expect(page.locator("#use-cases li")).toHaveCount(4)
  await expect(page.locator("#features h3")).toHaveCount(6)

  const cleanup = page.locator("#cleanup")
  await expect(cleanup.getByText("Let's meet on Wednesday.")).toBeVisible()
  await expect(cleanup.locator("del").first()).toHaveText("Tuesday, sorry,")
  await expect(cleanup.getByText("Deploy to production.")).toBeVisible()
})

test("platform choice carries across models, mic notice and install", async ({
  page,
}) => {
  await page.goto("/")
  const models = page.locator("#models")
  const install = page.locator("#install")

  await models.getByRole("tab", { name: "macOS" }).click()
  await expect(models.getByRole("listitem")).toHaveCount(6)
  await expect(models.getByText("Apple Speech", { exact: true })).toBeVisible()
  const macHeight = (await models.boundingBox())!.height

  await models.getByRole("tab", { name: "Windows" }).click()
  await expect(models.getByRole("listitem")).toHaveCount(4)
  await expect(models.getByText("Parakeet TDT v2")).toBeVisible()
  await expect(models.getByText("Core ML", { exact: false })).toHaveCount(0)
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

  for (const [platform, mic] of [
    ["macOS", "Using MacBook Pro Microphone"],
    ["Windows", "Using Shure MV7 USB Microphone"],
    ["Linux", "Using USB Condenser Microphone"],
  ]) {
    await models.getByRole("tab", { name: platform }).click()
    await page.getByRole("radio", { name: "Mic switched" }).click()
    await expect(page.getByText(mic)).toBeVisible()
  }
})

test("benchmark ratios match the values beside them", async ({ page }) => {
  await page.goto("/")
  const buttons = page.locator("#benchmarks button[aria-pressed]")
  await expect(buttons).toHaveCount(5)
  for (const text of await buttons.allInnerTexts()) {
    const [ratio, yap, wispr] = [
      /([\d.]+)×/,
      /×\s*([\d.]+)/,
      /vs\s*([\d.]+)/,
    ].map((pattern) => Number(text.match(pattern)![1]))
    // Within the rounding of the labels (launch shows 0.16 s for 158 ms).
    expect(Math.abs(wispr / yap - ratio) / ratio, text).toBeLessThan(0.02)
  }

  const table = page.getByRole("table", { name: /v0\.9\.0 measurements/ })
  await expect(
    table.getByRole("row", { name: "Idle memory (RSS) 68 MB 17 MB 43 MB" })
  ).toBeVisible()
  await expect(
    table.getByRole("row", { name: /Release to paste.* 101 ms 38 ms 105 ms/ })
  ).toBeVisible()
})

for (const width of [320, 390, 768]) {
  test(`nothing overflows or gets cut off at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 844 })
    await page.goto("/")
    for (const platform of ["macOS", "Windows", "Linux"]) {
      await page.locator("#models").getByRole("tab", { name: platform }).click()
      expect(
        await page.evaluate(() => document.documentElement.scrollWidth)
      ).toBe(width)
      const cut = await page
        .locator("#use-cases *, #cleanup *, #models *, #features *, table *")
        .evaluateAll(
          (nodes, max) =>
            nodes
              .filter((node) => !node.closest(".sr-only, caption"))
              .filter((node) => {
                const box = node.getBoundingClientRect()
                return (
                  box.width > 0 &&
                  (box.right > max + 0.5 ||
                    (node instanceof HTMLElement &&
                      node.scrollWidth > node.clientWidth + 1 &&
                      getComputedStyle(node).display !== "inline"))
                )
              })
              .map(
                (node) => `${node.tagName} ${node.textContent?.slice(0, 40)}`
              ),
          width
        )
      expect(cut).toEqual([])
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
  })
}

test("respects prefers-reduced-motion", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" })
  await page.goto("/")
  await expect(page.locator(".combo-row").first()).toHaveCSS("opacity", "1")
  await expect(page.locator(".hero-bubble")).toHaveCSS("opacity", "1")
  await expect(page.locator(".hero-screen .hud-bar").first()).toHaveCSS(
    "animation-name",
    "none"
  )
  await expect(page.locator(".hero-caret")).toHaveCount(0)
  await expect(page.locator(".hero-window li").last()).toBeVisible()
  for (const section of await page.locator(".reveal").all()) {
    await expect(section).toHaveCSS("opacity", "1")
  }
  await expect(page.locator(".cleanup-cut").first()).toHaveCSS(
    "background-size",
    "100% 1.5px"
  )
  await expect(
    page.getByRole("heading", { name: /Benchmarked against Wispr Flow/i })
  ).toBeVisible()
})

for (const width of [320, 1024]) {
  test(`hero stays in place through shortcut swaps and dictation at ${width}px`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 960 })
    await page.addInitScript(
      (agent) => {
        Object.defineProperty(navigator, "userAgent", { value: agent })
      },
      width === 320 ? "iPhone" : "Windows NT 10.0"
    )
    await page.goto("/")
    await page.locator(".hero-screen").waitFor()
    await page.evaluate(() => document.fonts.ready)

    const geometry = () =>
      page.evaluate(() =>
        [
          ".hero-description",
          ".combo",
          ".hero-v2 [data-cta]",
          ".hero-screen",
          ".hero-window",
        ].map((selector) =>
          document.querySelector(selector)!.getBoundingClientRect().toJSON()
        )
      )
    const initial = await geometry()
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
    const command = page.locator('.key[data-key="command"]').first()
    const clearance = await command.evaluate(
      (el) =>
        el.getBoundingClientRect().right -
        el.querySelector(".key-label")!.getBoundingClientRect().right
    )
    expect(clearance).toBeGreaterThanOrEqual(5)
    await expect(
      page.locator(".key, kbd").filter({ hasText: /right/i })
    ).toHaveCount(0)
    const current = page.locator(".combo-row[data-current]")
    const start = page.locator(".combo-start")
    const initialX = (await start.boundingBox())!.x
    await expect(current.locator(".key")).toHaveCount(1)
    await expect(page.locator(".hero-bubble-on")).toBeVisible()
    const bubble = await page.locator(".hero-bubble").boundingBox()
    const note = await page.locator(".hero-window").boundingBox()
    expect(
      bubble!.x >= note!.x + note!.width || bubble!.y >= note!.y + note!.height
    ).toBe(true)

    await expect(current.locator(".key")).toHaveCount(2)
    expect(await geometry()).toEqual(initial)
    await expect(page.locator(".hero-paste")).toBeVisible()
    expect((await start.boundingBox())!.x).toBeLessThan(initialX - 10)
    expect(await geometry()).toEqual(initial)
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth)
    ).toBe(width)
  })
}
