import './globals.css';
import { asset } from '../lib/base-path';

export const metadata = {
  metadataBase: new URL('https://mambo.build'),
  title: 'MAMBO — Mostly Autonomous, Managed Build Orchestration (mambo.build)',
  description:
    'MAMBO (mambo.build) is a self-hosted Rust control plane for coding agents: policy-gated autonomous merging, disjoint adversarial critique, atomic spend ceilings, and a SHA-256 hash-chained evidence store.',
  alternates: { canonical: 'https://mambo.build/' },
  icons: {
    icon: [
      { url: asset('/assets/favicon.svg'), type: 'image/svg+xml' },
      { url: asset('/favicon-48.png'), type: 'image/png', sizes: '48x48' },
    ],
    apple: [{ url: asset('/apple-touch-icon.png'), sizes: '180x180' }],
  },
  openGraph: {
    title: 'MAMBO — Mostly Autonomous, Managed Build Orchestration',
    description:
      'A coding agent is a power tool. MAMBO is the factory that operates power tools—and merges itself when the evidence bar clears.',
    url: 'https://mambo.build/',
    type: 'website',
    images: ['https://mambo.build/og-image.png'],
  },
  twitter: {
    card: 'summary_large_image',
    title: 'MAMBO — Mostly Autonomous, Managed Build Orchestration',
    description:
      'A coding agent is a power tool. MAMBO is the factory that operates power tools—and merges itself when the evidence bar clears.',
    images: ['https://mambo.build/og-image.png'],
  },
};

const JSON_LD = {
  '@context': 'https://schema.org',
  '@type': 'SoftwareApplication',
  name: 'MAMBO — Mostly Autonomous, Managed Build Orchestration',
  alternateName: 'mostlyautonomous.dev',
  url: 'https://mambo.build',
  applicationCategory: 'DeveloperApplication',
  operatingSystem: 'macOS, Linux',
  programmingLanguage: 'Rust',
  description:
    'MAMBO is a self-hosted Rust control plane for coding agents: policy-gated autonomous merging, disjoint adversarial critique, atomic spend ceilings, and a SHA-256 hash-chained evidence store. It industrializes the SOLO Protocol.',
  author: { '@type': 'Person', name: 'Mario Guerra', url: 'https://marioguerra.xyz' },
};

export default function RootLayout({ children }) {
  return (
    <html lang="en">
      <head>
        <meta name="color-scheme" content="dark light" />
        <link rel="preconnect" href="https://fonts.googleapis.com" />
        <link rel="preconnect" href="https://fonts.gstatic.com" crossOrigin="anonymous" />
        <link
          href="https://fonts.googleapis.com/css2?family=Inter:wght@400;500;600;700&family=JetBrains+Mono:wght@500;700&family=Space+Grotesk:wght@700&display=swap"
          rel="stylesheet"
        />
        <script
          type="application/ld+json"
          dangerouslySetInnerHTML={{ __html: JSON.stringify(JSON_LD) }}
        />
      </head>
      <body>{children}</body>
    </html>
  );
}
