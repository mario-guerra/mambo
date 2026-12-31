/* MAMBO Pipeline Workbench — ES-module entry point.
 *
 * Every view, builder, and poller lives in ./js/* modules. This file only
 * boots the app after the document is ready, so the browser loads the whole
 * graph through the GET-only embedded asset routes.
 */
import { bootstrap } from './js/app.js';

function start() {
  bootstrap();
}

if (typeof document !== 'undefined') {
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', start, { once: true });
  } else {
    start();
  }
}

