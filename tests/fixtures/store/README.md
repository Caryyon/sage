# Store fixtures

- `v1-sage-0.8.1.bin` — a format-1 `knowledge.bin` written by SAGE 0.8.1's store code (commit
  f3ccaf7, `src/knowledge/store.rs`), for the migration tests in `src/knowledge/store.rs`
  (`a_format_1_store_from_sage_0_8_1_reads_and_becomes_format_2_on_its_first_save`).
  Embedder id `test:fixture-v1`, dim 8. Made with `KnowledgeStore::new` and
  `upsert_document_at` (timestamps from 1_700_000_000): `notes/alpha.md` (2 passages),
  `notes/beta.md` (3), `notes/gamma.md` (1), `notes/delta.md` (1); then `notes/delta.md` replaced
  (2 passages, hash `hash-delta-2`), `notes/gamma.md` removed, `record_access(&[0, 2],
  1_700_000_020)`, importance 0.9 on `notes/beta.md`, `save`. Result: 7 chunks, 3 sources,
  `next_id` 9. Embedding `j` of vector `i` of document `k`:
  `((k*13 + i*7 + j*3) % 11) - 5 + 0.25*j` (delta's replacement uses `k` = 9), normalised.
