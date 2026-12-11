// Vitest tests force a fresh module instance per case by appending a unique
// `?query` suffix to dynamic import specifiers (Vite resolves the file and
// treats each distinct query as a separate module). `tsc --noEmit` cannot
// resolve such specifiers (TS2307), so these wildcard ambient declarations
// type each query-suffixed import as the underlying module. Runtime behavior
// is unchanged; this file only exists for the type checker.
declare module "@/src/config?*" {
  export * from "@/src/config";
}

declare module "@/src/store?*" {
  export * from "@/src/store";
}
