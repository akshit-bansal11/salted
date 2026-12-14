"use client";

import { useEffect, useRef } from "react";

/**
 * The narrow-screen menu: a native <details>, closed again when a link inside it is
 * followed or Escape is pressed (focus returns to the summary). Plain listeners rather
 * than React handlers, because <details> is not an interactive element to the linter.
 */
export function MobileMenu({ children }: { children: React.ReactNode }) {
  const ref = useRef<HTMLDetailsElement>(null);

  useEffect(() => {
    const menu = ref.current;
    if (!menu) return;
    const onClick = (event: MouseEvent) => {
      if (event.target instanceof Element && event.target.closest("a")) {
        menu.open = false;
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || !menu.open) return;
      menu.open = false;
      menu.querySelector("summary")?.focus();
    };
    menu.addEventListener("click", onClick);
    menu.addEventListener("keydown", onKeyDown);
    return () => {
      menu.removeEventListener("click", onClick);
      menu.removeEventListener("keydown", onKeyDown);
    };
  }, []);

  return (
    <details ref={ref} className="relative xl:hidden">
      {children}
    </details>
  );
}
