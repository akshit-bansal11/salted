import { Button } from "@/components/ui/button";
import { LATEST_RELEASE, RELEASED, RELEASE_NOTE } from "@/lib/nav";
import { cn } from "@/lib/utils";

/** The Download button, or a plain note until the first release exists (RELEASED in nav.ts). */
export function DownloadButton({
  size,
  className,
  children,
}: {
  size?: "default" | "sm";
  className?: string;
  children: React.ReactNode;
}) {
  if (!RELEASED) {
    return (
      <Button
        asChild
        size={size}
        variant="ghost"
        className={cn("text-dim cursor-default hover:bg-transparent", className)}
      >
        <span>{RELEASE_NOTE}</span>
      </Button>
    );
  }
  return (
    <Button asChild size={size} className={className}>
      <a href={LATEST_RELEASE} target="_blank" rel="noreferrer noopener">
        {children}
      </a>
    </Button>
  );
}
