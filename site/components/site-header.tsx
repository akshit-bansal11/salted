import { Menu } from "lucide-react";
import Image from "next/image";
import Link from "next/link";
import { DownloadButton } from "@/components/download-button";
import { GithubMark } from "@/components/icons/github";
import { MobileMenu } from "@/components/mobile-menu";
import { ThemeToggle } from "@/components/theme-toggle";
import { Button } from "@/components/ui/button";
import { LANDING_LINKS, LATEST_RELEASE, RELEASE_NOTE, RELEASED, REPO } from "@/lib/nav";

const MENU_LINK =
  "text-foreground hover:bg-faint flex min-h-11 items-center rounded-xl px-3 text-body-sm";

function MenuLink({
  href,
  external = false,
  children,
}: {
  href: string;
  external?: boolean;
  children: React.ReactNode;
}) {
  return (
    <li>
      {external ? (
        <a href={href} target="_blank" rel="noreferrer noopener" className={MENU_LINK}>
          {children}
        </a>
      ) : (
        <a href={href} className={MENU_LINK}>
          {children}
        </a>
      )}
    </li>
  );
}

/**
 * The first thing a keyboard reaches: past the header and its menus, to the page's own
 * <main id="main">. Hidden until focused.
 */
export function SkipLink() {
  return (
    <a
      href="#main"
      className="bg-card text-foreground shadow-lift sr-only z-50 rounded-xl px-4 font-bold focus:not-sr-only focus:fixed focus:top-2 focus:left-2 focus:flex focus:min-h-11 focus:items-center"
    >
      Skip to content
    </a>
  );
}

/**
 * Sticky header. The narrow-screen menu is a native <details> (MobileMenu closes it on a
 * link click or Escape). Below `sm` its summary is an icon alone, so the header fits a
 * 360px screen with the theme toggle in it.
 */
export function SiteHeader() {
  return (
    <>
      <SkipLink />
      <header className="border-line bg-background/80 sticky top-0 z-40 border-b backdrop-blur-xl">
        <div className="mx-auto flex h-16 max-w-[90rem] items-center gap-2 px-4 md:gap-3 md:px-6">
          <Link
            href="/"
            className="flex min-h-11 items-center gap-2 rounded-lg text-xl font-black tracking-[-0.01em]"
          >
            {/* The small drawing: at 28px the full icon's detail blurs. */}
            <Image src="/icon-small.svg" width={28} height={28} unoptimized alt="" />
            Salted
          </Link>

          <div className="flex-1" />

          <nav aria-label="Sections" className="hidden items-center gap-1 xl:flex">
            {LANDING_LINKS.map((link) => (
              <a
                key={link.href}
                href={link.href}
                className="text-dim hover:text-foreground flex min-h-11 items-center rounded-full px-3 text-body-sm font-bold transition-colors"
              >
                {link.label}
              </a>
            ))}
          </nav>

          <Button asChild size="sm" variant="ghost" className="hidden md:inline-flex">
            <a href={REPO} target="_blank" rel="noreferrer noopener">
              <GithubMark className="size-4" />
              GitHub
            </a>
          </Button>

          <ThemeToggle />

          <DownloadButton size="sm" className="hidden lg:inline-flex">
            Download
          </DownloadButton>

          <MobileMenu>
            <summary className="bg-faint text-foreground grid h-11 min-w-11 cursor-pointer list-none place-items-center rounded-full px-3 text-body-sm font-bold sm:px-4 [&::-webkit-details-marker]:hidden">
              <span className="flex items-center gap-1.5">
                <Menu aria-hidden className="size-4" />
                <span className="sr-only sm:not-sr-only">Menu</span>
              </span>
            </summary>
            <div className="bg-card shadow-lift absolute right-0 mt-2 max-h-[75vh] w-[min(20rem,calc(100vw-2rem))] overflow-y-auto rounded-2xl p-2">
              <nav aria-label="Menu">
                <div className="mb-2">
                  <p className="label px-3 pt-2 pb-1">This page</p>
                  <ul>
                    {LANDING_LINKS.map((link) => (
                      <MenuLink key={link.href} href={link.href}>
                        {link.label}
                      </MenuLink>
                    ))}
                  </ul>
                </div>
                <div>
                  <p className="label px-3 pt-2 pb-1">Elsewhere</p>
                  <ul>
                    <MenuLink href={REPO} external>
                      GitHub
                    </MenuLink>
                    {RELEASED ? (
                      <MenuLink href={LATEST_RELEASE} external>
                        Download
                      </MenuLink>
                    ) : (
                      <li>
                        <span className={`${MENU_LINK} text-dim`}>{RELEASE_NOTE}</span>
                      </li>
                    )}
                  </ul>
                </div>
              </nav>
            </div>
          </MobileMenu>
        </div>
      </header>
    </>
  );
}
