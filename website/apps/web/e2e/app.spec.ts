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
      name: /Voice dictation for Mac, Windows/i,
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
  await expect(page.getByText("Using MacBook Pro Microphone")).toBeVisible()

  // Benchmarks interactive charts + a11y checks
  await expect(page.getByText("177×", { exact: true }).first()).toBeVisible()
  await expect(
    page.getByText("616.3 MB", { exact: true }).first()
  ).toBeVisible()
  await expect(page.getByText("24 MB", { exact: true }).first()).toBeVisible()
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
  const macTab = page.getByRole("tab", { name: "macOS" })
  const winTab = page.getByRole("tab", { name: "Windows" })
  const linuxTab = page.getByRole("tab", { name: "Linux" })

  await macTab.click()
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
  ).toHaveAttribute("href", /windows-x64-setup\.exe$/)

  await page.keyboard.press("ArrowRight")
  await expect(linuxTab).toBeFocused()
  await expect(linuxTab).toHaveAttribute("aria-selected", "true")
  await expect(
    page.getByRole("link", { name: /Download \.tar\.gz/ })
  ).toHaveAttribute("href", /yap-v0\.5\.1-linux-x86_64\.tar\.gz$/)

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

test("no horizontal overflow at 390px phone width", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto("/")
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth > window.innerWidth
  )
  expect(overflow).toBe(false)
})

test("respects prefers-reduced-motion", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" })
  await page.goto("/")
  await expect(
    page.getByRole("heading", { name: /Benchmarked against Wispr Flow/i })
  ).toBeVisible()
})
