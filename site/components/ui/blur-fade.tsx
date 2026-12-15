"use client";

import { motion, useInView } from "motion/react";
import { useRef, useSyncExternalStore } from "react";
import { cn } from "@/lib/utils";

/** Never notifies: the value flips once, when hydration swaps the snapshot. */
const subscribe = () => () => {};

/**
 * A short lift and fade, once, when the block scrolls into view. The server and the
 * first client render show the block as it is (opacity 1, no blur), so the page is
 * readable with no JavaScript and before it arrives; only after mount is a block that
 * is still off screen tucked away to be revealed.
 */
export function BlurFade({
  children,
  className,
  duration = 0.3,
  offset = 8,
}: {
  children: React.ReactNode;
  className?: string;
  duration?: number;
  offset?: number;
}) {
  const ref = useRef(null);
  const inView = useInView(ref, { once: true, margin: "-50px" });
  const mounted = useSyncExternalStore(
    subscribe,
    () => true,
    () => false,
  );
  const shown = !mounted || inView;

  return (
    <motion.div
      ref={ref}
      initial={false}
      animate={
        shown
          ? { y: 0, opacity: 1, filter: "blur(0px)" }
          : { y: offset, opacity: 0, filter: "blur(6px)" }
      }
      // Hiding is instant (nothing is seen leaving); only the reveal is timed.
      transition={shown ? { duration, ease: "easeOut" } : { duration: 0 }}
      // Under prefers-reduced-motion nothing moves or blurs: these override the
      // inline styles motion writes, so the content is simply there. Done in CSS,
      // not with useReducedMotion, so the server and client markup stay identical.
      className={cn(
        className,
        "motion-reduce:opacity-100! motion-reduce:filter-none! motion-reduce:transform-none!",
      )}
    >
      {children}
    </motion.div>
  );
}
