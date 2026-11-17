# model-gateway

This crate exposes the Phase 1 gateway as an **in-process library API**. The
loopback-TLS service surface is deferred because it is not required by the P1
planning loop. Routing is loaded once when `Gateway` is constructed; create a
new gateway to adopt a new routing-table version.
