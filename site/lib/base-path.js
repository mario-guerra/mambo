// Build-time base path helper for references that Next does not rewrite
// automatically (public/ asset URLs in <img>/<link>/metadata). next/link and
// CSS url()s served through the bundler are already basePath-aware.
export const BASE_PATH = process.env.NEXT_PUBLIC_BASE_PATH || '';

export function asset(path) {
  return `${BASE_PATH}${path}`;
}
