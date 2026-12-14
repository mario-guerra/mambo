import type { Config } from "tailwindcss";

/**
 * Rehearsal v3 readiness-foundation theme. Every color referenced here maps
 * to a CSS custom property defined once in app/globals.css; no raw UI hex
 * value is introduced here or elsewhere in the product. Mirrors
 * products/video-call-evaluation/tailwind.config.ts.
 */
const config: Config = {
  content: ["./app/**/*.{ts,tsx}"],
  theme: {
    extend: {
      colors: {
        bg: "var(--color-bg)",
        surface: "var(--color-surface)",
        border: "var(--color-border)",
        text: "var(--color-text)",
        "text-muted": "var(--color-text-muted)",
        danger: "var(--color-danger)",
      },
      fontFamily: {
        sans: ["var(--font-sans)"],
      },
      borderRadius: {
        md: "var(--radius-md)",
      },
    },
  },
  plugins: [],
};
export default config;
