package harness

import "syscall"

// errConnReset is the error a connection reset by its peer fails with.
var errConnReset = syscall.WSAECONNRESET
