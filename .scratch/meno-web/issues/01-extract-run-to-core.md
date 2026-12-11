# Extract the run model into core

Status: resolved

Moved `Run`, `RunEnv`, `Feed`, `Questions`, `Jobs` and `Ask` into `meno-core::session`. Key input is a front-end-neutral `KeyEvent`; `Jobs` reports to a sink. The terminal's behaviour and scenario tests are unchanged.
