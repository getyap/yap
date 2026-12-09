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

test("renders hero, interactive HUD states, benchmarks, and install section", async ({
  page,
}) => {
  const errors: string[] = []
  page.on("pageerror", (e) => errors.push(e.message))

  await page.goto("/")
  await expect(
    page.getByRole("heading", {
      level: 1,
      name: /Voice dictation for Mac, Windows/i,
    })
  ).toBeVisible()

  // Switch interactive HUD states
  await page.getByRole("radio", { name: "Copy card" }).click()
  await expect(page.getByLabel("Copy card HUD")).toBeVisible()
  await page.getByRole("button", { name: "Copy", exact: true }).click()
  await expect(page.getByRole("button", { name: "Copied" })).toBeVisible()

  await page.getByRole("radio", { name: "Mic switched" }).click()
  await expect(page.getByText("Using MacBook Pro Microphone")).toBeVisible()

  // Benchmarks interactive charts present
  await expect(page.getByText("177×", { exact: true }).first()).toBeVisible()
  await expect(
    page.getByText("616.3 MB", { exact: true }).first()
  ).toBeVisible()
  await expect(page.getByText("24 MB", { exact: true }).first()).toBeVisible()
  await page.getByRole("radio", { name: "Log scale" }).click()
  await expect(page.getByText("Logarithmic (0.1% – 100%)")).toBeVisible()
  await page.getByRole("button", { name: /Memory 36×/i }).click()
  await expect(page.getByText("Saves 847 MB RAM")).toBeVisible()

  // Platform tabs and copyable commands
  await page.getByRole("tab", { name: "Linux" }).click()
  await expect(
    page.getByRole("link", { name: /Download \.tar\.gz/ })
  ).toHaveAttribute("href", /yap-v0\.5\.1-linux-x86_64\.tar\.gz$/)
  await page
    .getByRole("button", { name: "Copy one-line install command" })
    .click()
  await page.getByRole("tab", { name: "Windows" }).click()
  await expect(
    page.getByRole("link", { name: /Download installer/ })
  ).toHaveAttribute("href", /windows-x64-setup\.exe$/)
  await page.getByRole("tab", { name: "macOS" }).click()
  await page
    .getByRole("button", { name: "Copy build from source command" })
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
