import type { Metadata, Viewport } from "next";
import { ThemeProvider } from "@/components/theme-provider";
import { SITE, SOCIAL_IMAGE } from "@/lib/nav";
import "./globals.css";

/*
  The site sets text in the system's own fonts, as the app does: no font is fetched,
  at build time or in the browser. Edgepad's site loads Lato and JetBrains Mono
  through next/font/google; that is the one part of its stack not copied here.
*/

const TITLE = "Salted: an encrypted vault that never goes online";
const DESCRIPTION =
  "Passwords, environment keys and backup codes in one encrypted file on your own computer. AES-256-GCM, Argon2id. No account, no sync, no network. Open source.";

export const metadata: Metadata = {
  // Every relative URL in metadata (Open Graph, canonical) resolves against this.
  metadataBase: new URL(SITE),
  // The one page: its title is the default and the canonical link is its own, so
  // a future page never inherits "/" by accident.
  title: TITLE,
  description: DESCRIPTION,
  alternates: { canonical: "/" },
  applicationName: "Salted",
  authors: [{ name: "akshit-bansal11" }],
  openGraph: {
    title: TITLE,
    description: DESCRIPTION,
    type: "website",
    url: "/",
    siteName: "Salted",
    images: [SOCIAL_IMAGE],
  },
  twitter: {
    card: "summary_large_image",
    images: [SOCIAL_IMAGE],
  },
};

export const viewport: Viewport = {
  themeColor: [
    { media: "(prefers-color-scheme: light)", color: "#f6f6f4" },
    { media: "(prefers-color-scheme: dark)", color: "#101214" },
  ],
};

export default function RootLayout({
  children,
}: Readonly<{ children: React.ReactNode }>) {
  return (
    <html lang="en" suppressHydrationWarning>
      <body className="font-sans">
        <ThemeProvider
          attribute="class"
          defaultTheme="system"
          enableSystem
          disableTransitionOnChange
        >
          {children}
        </ThemeProvider>
      </body>
    </html>
  );
}
