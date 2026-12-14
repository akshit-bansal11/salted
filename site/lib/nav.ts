/** The landing page's own anchors, shared by the header's links and its narrow-screen menu. */
export const LANDING_LINKS: { href: string; label: string }[] = [
  { href: "#protects", label: "What it protects" },
  { href: "#vault", label: "How it works" },
  { href: "#quantum", label: "Quantum computers" },
  { href: "#get", label: "Download" },
  { href: "#verify", label: "Verify" },
  { href: "#faq", label: "FAQ" },
];

// The repository keeps its old name until the rename; only the links change then.
export const REPO = "https://github.com/akshit-bansal11/salted";
export const LATEST_RELEASE = `${REPO}/releases/latest`;

/** False until the first release is published; flip it to bring every Download button back. */
export const RELEASED = false;
export const RELEASE_NOTE = "Coming with 1.0.0";

/** The site's one origin. Canonical links, the sitemap and robots.txt all resolve against it. */
export const SITE = "https://makeitsalted.com";

/** Where people write for help. Also in the app (ui/state.js) and the README. */
export const SUPPORT_EMAIL = "support@makeitsalted.app";

/** The link preview every page shares. The image file is made separately. */
export const SOCIAL_IMAGE = {
  url: "/social-preview.png",
  width: 1280,
  height: 640,
  alt: "Salted. Make it salted. An encrypted vault that never connects to the internet.",
};
