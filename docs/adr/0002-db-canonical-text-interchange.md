# 0002: SQLite is canonical; text files are interchange

Status: accepted

Decks, items, memory state and history live in SQLite. Deck files are imported and exported, not synced. This keeps review history robust and lets generated or edited items live without stable file IDs.

**Amendment (ADR 0010):** decks now travel as `.meno` archives, which hold questions, notes and, optionally, review history, so a file can restore a whole deck. The text deck format and CSV/TSV are import-only. SQLite is still canonical and files are still imported and exported, not synced.
