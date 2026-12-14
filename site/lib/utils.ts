import { type ClassValue, clsx } from "clsx";
import { extendTailwindMerge } from "tailwind-merge";

// `text-body-sm` is a font size (see --text-body-sm in globals.css). Without this,
// tailwind-merge reads it as a text colour and drops a real colour class beside it.
const twMerge = extendTailwindMerge({
  extend: { classGroups: { "font-size": [{ text: ["body-sm"] }] } },
});

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}
