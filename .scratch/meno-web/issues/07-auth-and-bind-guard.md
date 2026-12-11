# Access token, bind guard, origin and host checks

Status: resolved

Non-loopback bind refuses to start without a token. Cookie or bearer auth, constant-time compare, same-origin check on mutating requests, host check on loopback without a token, 4 MB body cap.
