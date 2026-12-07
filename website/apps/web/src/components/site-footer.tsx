const REPO_URL = "https://github.com/mohiwalla/fishpr-mac"
const RELEASE_URL =
  "https://github.com/mohiwalla/fishpr-mac/releases/tag/v0.2.0"
const UPSTREAM_URL = "https://github.com/srafis/fishpr"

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
            className="size-[18px] rounded-[4px] object-contain"
          />
          <span className="font-medium text-foreground/90">fishpr-mac</span>
          <span aria-hidden className="text-white/20">
            ·
          </span>
          <span>MIT License</span>
          <span aria-hidden className="text-white/20">
            ·
          </span>
          <span>
            Inspired by{" "}
            <a
              href={UPSTREAM_URL}
              target="_blank"
              rel="noreferrer"
              className="text-foreground/75 transition-colors hover:text-foreground"
            >
              srafis/fishpr
            </a>
          </span>
        </div>

        <div className="flex items-center gap-6">
          <a
            href={RELEASE_URL}
            target="_blank"
            rel="noreferrer"
            className="transition-colors hover:text-foreground"
          >
            v0.2.0 Release
          </a>
          <a
            href={REPO_URL}
            target="_blank"
            rel="noreferrer"
            className="transition-colors hover:text-foreground"
          >
            GitHub
          </a>
        </div>
      </div>
    </footer>
  )
}
