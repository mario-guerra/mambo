import "./globals.css";

export const metadata = { title: "Rehearsal v2 — scaffold" };

export default function Layout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="en">
      <body>{children}</body>
    </html>
  );
}
