# fluid dashboards

A dense, dark, keyboard-first dashboard starter: Turbo monorepo, Vite + React 19, shadcn/ui ([Base UI](https://base-ui.com), `base-nova` style, Tailwind v4) and [UI SDK](https://ui-sdk.dev) for custom behaviors.

| Page | Path | What it shows |
| --- | --- | --- |
| Overview | `/` | KPI tiles, revenue chart (monotone 4px line, prox-style scrubbing: the crosshair and tooltip glide between frame-coalesced readings, recorded values snap to real samples, the dotted projection is labelled Projected; tap to inspect on touch, ←/→/Home/End from the keyboard), channel meters |
| Customers | `/customers` | TanStack Table v9: search (`/`, `?q=` in the URL), status and plan filters, sorting, selection, pagination, row menu, confirmed archive with undo |
| Settings | `/settings` | Profile form with inline and server errors, density and notification preferences, copy-in-place key, confirmed reset |

All data is generated locally (`apps/web/src/lib/data.ts`); the "API" is an in-memory mock with latency, so busy states are real and nothing leaves the browser.

## Run

Requires Node 20.19+ and npm.

```bash
npm install
npm run dev          # http://localhost:5173
npm run build        # typecheck + production build (turbo)
npm run lint
npm run typecheck
npx playwright install chromium   # once
npm test             # Playwright end-to-end suite
```

## Layout

```
apps/web            Vite app: routes, pages, app components, e2e tests
packages/ui         shared shadcn components and the global theme (globals.css)
```

Add shadcn components from `apps/web`: `npx shadcn@latest add <name>`. They land in `packages/ui/src/components` and use Base UI (`@base-ui/react`); compose triggers with `render={<Button />}`, not `asChild`.

## Where UI SDK is used

- **Command palette** (`⌘K` / `Ctrl+K`): `Dialog` + `Command` for focus, filtering, `aria-activedescendant` and the global shortcut.
- **Segmented controls** (range, status, density): one tab stop, arrow keys, sliding indicator.
- **Shortcuts**: `useShortcut` for `/` (search) and `?` (help), scoped `Escape` to clear search, and `shortcuts.list()` to build the help dialog.
- **Meter**: channel share bars with correct meter semantics.

shadcn on Base UI covers the rest: buttons, inputs, select, menus, alert dialogs, switches, table and Sonner toasts.

## Design rules

- shadcn v4 neutral, dark only: `#000000` page, `#0a0a0a` cards, `#141414` popovers, 1px `white/10` borders. No blue-tinted grays. Color belongs to data, brand logos, the one accent each use case borrows from its app, and the desktop wallpaper (`.desktop`). Status badges are max-one's green (`bg-green-950 text-green-300`), and `--yap` is the same green. The footer keeps its original teal.
- Only `#benchmarks` is technical. Everywhere else, say what Yap does for someone, never what it's made of. A test fails on words like HUD, pill or ONNX outside that section.
- `#benchmarks` is macOS only: four charts (`bench-charts.tsx`, numbers in `lib/benchmarks.ts`), linear from zero, in the unit that was measured, with a value on every bar. `--yap` green marks Yap and nothing else. Hex is always `Hex (Rust)`. Leave an app out of a chart rather than estimate its number, and say in the notes which build Yap's numbers came from. The e2e suite repeats every reading by hand, so a new measurement changes both files.
- Every spoken correction on the page is the cleanup model's real output. `#cleanup` shows its four pairs, and the hero takes the rest from `Tests/cleanup.tsv` and `crates/yap-core/src/cleanup/mod.rs`. The model leaves some corrections alone, so a made-up pair can be false.
- `lib/text-context.ts` and `lib/fuzzy.ts` are ports of `TextContextFormatter.swift` and `FuzzySearch.swift`. Change them together, or the demos stop behaving like the app.
- Nothing makes a sound until someone clicks for it. Sounds (`lib/sounds.ts`) and music (`lib/jukebox.ts`) are synthesized, so there are no audio files, and the music stops when its section or the tab goes away.
- The hero shortcut line runs on one spring: `hero-keys.tsx` writes `--p` and each row's `--fit`, and the words and caps derive from them in `styles.css`. Giving any part its own timing makes the words lag behind the keys again. Nothing masks or clips the caps: a wide row shrinks to the space between the words instead, because any edge near a cap also slices its blur. The vertical blur comes from the spring's speed on each frame and reaches exactly `0 0`, with the filter removed, before the caps settle.
- The hero demo never shifts anything. A line that has landed keeps its own element and full windows scroll, because moving an element counts as layout shift. Demos that play on arrival (`useArrival`) rest on their finished state, so nothing is blank before you reach it.
- `#cleanup` edits each sentence in place. `lib/sand.ts` redraws the cut words off screen and turns every lit pixel into a grain, while a mask on the real text follows the same wind (`WIND_MS`). The canvas is decoration: the words, the gap and the reading order are all in the DOM, and reduced motion skips straight to the result.
- Tab panels that switch by platform share one grid cell (`.tab-stack`), and model rows have one height (`--row`). Letting panels stack makes the page taller for one layout while both are mounted, and scroll anchoring then throws the reader up by a whole panel.
- `usePress` listens for the release on the window. Anything bound to the button alone misses a release outside it, and the key stays down.
- `@property` is global. Registering a short name like `--x` changes every `--x` on the page, so give registered properties a specific name.
- Geist for UI, Geist Mono for numbers. 14/20 base, 36px controls, 32px small.
- Spacing (from prox / high-quality-leads): header and page share one centered 1440px container, so page content starts on the header title edge at every width; 24px page padding (16px on phones), 256px sidebar with 8px padding and 32px items, 16px between cards. Wide cards pad 16px top/bottom and 24px at the sides (12/16px on phones); narrow tiles pad evenly. List rows are at least 56px with 16/20px padding; table rows inset 16px; settings is a centered `max-w-3xl` column with sections 32px apart and the heading above the card.
- Every control works from the keyboard with a visible focus ring; dialogs return focus.
- View choices (range, filters, density, toggles) persist in `localStorage` and are validated on restore.
- Fluid grids (`auto-fit` / `minmax`), no horizontal page scroll at 390px, `prefers-reduced-motion` respected.

## Tests

`apps/web/e2e/app.spec.ts` covers the hero demo by mouse, keyboard and by itself, layout shift across all nine dictations, the keycap spring, its blur and its room, every sound, the sand and the cleanup switch, the six feature cards, a hold that ends off the key, every benchmark reading at 320, 375, 768 and 1440px, tooltips, platform sync, scroll position while switching systems, overflow, console errors and reduced motion. A route guard fails any test that makes a non-localhost request.
