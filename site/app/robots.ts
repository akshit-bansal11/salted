import type { MetadataRoute } from "next";
import { SITE } from "@/lib/nav";

// A static export has no server to answer at request time, so the file is written at build.
export const dynamic = "force-static";

// Every crawler, search or AI, may read every page: the site is public documentation
// and has nothing to hide. No bot is named or blocked here.
export default function robots(): MetadataRoute.Robots {
  return {
    rules: { userAgent: "*", allow: "/" },
    sitemap: `${SITE}/sitemap.xml`,
  };
}
