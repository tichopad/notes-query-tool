# Delayed receipts after deployment

The receipt worker rejected jobs because its signing key still pointed to the retired vault entry. Restarting the process without changing that reference did not help.

We replayed failed jobs from the dead-letter queue after switching the signing key. The replay was safe because receipt identifiers are idempotent.
