import { REPO, SUPPORT_EMAIL } from "@/lib/nav";

const LINK =
  "text-dim hover:text-foreground flex min-h-11 items-center rounded-lg transition-colors";

export function SiteFooter() {
  return (
    <footer className="border-line mt-16 border-t">
      <div
        id="support"
        className="mx-auto flex max-w-[90rem] flex-col gap-4 px-4 py-8 text-[0.9375rem] md:flex-row md:items-center md:justify-between md:px-6"
      >
        <div>
          <p className="text-lg font-black">Salted</p>
          <p className="text-dim mt-1">
            Open source under the MIT licence. This site loads nothing from anywhere
            else, and the app makes no network requests.
          </p>
          <p className="text-dim mt-1">
            Help:{" "}
            <a
              href={`mailto:${SUPPORT_EMAIL}`}
              className="text-foreground underline underline-offset-4"
            >
              {SUPPORT_EMAIL}
            </a>
          </p>
        </div>
        <div className="flex flex-wrap gap-x-5">
          <a href={REPO} target="_blank" rel="noreferrer noopener" className={LINK}>
            Source
          </a>
          <a
            href={`${REPO}/blob/HEAD/LICENSE`}
            target="_blank"
            rel="noreferrer noopener"
            className={LINK}
          >
            MIT licence
          </a>
          <a
            href={`${REPO}/blob/HEAD/SECURITY.md`}
            target="_blank"
            rel="noreferrer noopener"
            className={LINK}
          >
            Security
          </a>
          <a
            href={`${REPO}/blob/HEAD/docs/DESIGN.md`}
            target="_blank"
            rel="noreferrer noopener"
            className={LINK}
          >
            Design
          </a>
          <a href="#top" className={LINK}>
            Back to top
          </a>
        </div>
      </div>
    </footer>
  );
}
