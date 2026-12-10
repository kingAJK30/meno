# 0002: SQLite is canonical; text files are interchange

Status: accepted

Decks, items, memory state and history live in SQLite. Deck files are imported and exported, not synced. This keeps review history robust and lets generated or edited items live without stable file IDs.
