# 0005: Auto-generation adds directly, behind a quality gate

Status: accepted

After each test, N questions (default 5, 0 disables) are generated in the background and added directly to the deck, with no review queue. Safeguards: a verifier pass, text-similarity dedupe, an AI badge, and one-key flag and delete.

**Amendment, labels (requested by the user):** generated questions are no longer visibly marked. The `source` column still records where each item came from, and the flag and delete keys remain the way to deal with a bad one. The cost is that a generated question can no longer be told apart from an authored one at a glance.

**Amendment (found by running it against a real model):** trigram text similarity cannot see paraphrases, and the first live run added 3 near-duplicates out of 5. The verifier is now shown the closest existing questions and must flag semantic duplicates; text similarity remains as a cheap pre-filter. The generation prompt also asks for different facts on the same topics, not rewordings of missed questions. Revisit if bad items prove common.
