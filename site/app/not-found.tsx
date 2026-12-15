import type { Metadata } from "next";
import Link from "next/link";
import { Button } from "@/components/ui/button";

export const metadata: Metadata = {
  title: "Page not found",
  robots: { index: false },
};

export default function NotFound() {
  return (
    <main className="mx-auto grid min-h-dvh max-w-[40rem] content-center gap-4 px-4 py-14">
      <h1 className="text-4xl font-black tracking-[-0.02em]">Page not found</h1>
      <p className="text-dim text-lg">
        There is nothing at this address. The whole site is one page.
      </p>
      <div>
        <Button asChild>
          <Link href="/">Back to the home page</Link>
        </Button>
      </div>
    </main>
  );
}
