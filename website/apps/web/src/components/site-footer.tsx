import { RELEASE_URL, REPO_URL, VERSION } from "@/lib/release"

export function SiteFooter() {
  return (
    <footer className="border-t border-white/[0.06] py-10">
      <div className="site-container flex flex-col justify-between gap-4 text-[13px] text-muted-foreground sm:flex-row sm:items-center">
        <div className="flex items-center gap-2.5">
          <img
            src="/icon.png"
            alt=""
            width={18}
            height={18}
            className="size-[18px] object-contain"
          />
          <span className="font-medium text-foreground/90">Yap</span>
          <span aria-hidden className="text-white/20">
            ·
          </span>
          <a
            href={`${REPO_URL}/blob/main/LICENSE`}
            target="_blank"
            rel="noopener noreferrer"
            className="transition-colors hover:text-foreground"
          >
            MIT License
          </a>
        </div>

        <div className="flex flex-wrap items-center gap-x-6 gap-y-2">
          <a
            href={`${REPO_URL}/blob/main/PLATFORM-PARITY.md`}
            target="_blank"
            rel="noopener noreferrer"
            className="transition-colors hover:text-foreground"
          >
            Platform support
          </a>
          <a
            href={RELEASE_URL}
            target="_blank"
            rel="noopener noreferrer"
            className="transition-colors hover:text-foreground"
          >
            {VERSION} release
          </a>
          <a
            href={REPO_URL}
            target="_blank"
            rel="noopener noreferrer"
            className="transition-colors hover:text-foreground"
          >
            GitHub
          </a>
        </div>
      </div>
    </footer>
  )
}
