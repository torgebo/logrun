Research the principles of Tiger Style as it applies to systems programming on Unix

Researching Tiger Style for Unix systems programming.

I'll read the TigerBeetle style guide itself, then look at how its ideas meet Unix realities such as I/O, memory, errors and signals.

Tiger Style is TigerBeetle's coding guide. Its priorities are safety first, then performance, then developer experience, and its safety rules build on NASA's Power of Ten. The guide doesn't discuss Unix or syscalls directly, so the Unix mapping below is my synthesis from TigerBeetle's posts, man pages and kernel docs. github.com

Core principles

Bound everything: recursion is out, and each loop and queue gets a fixed cap. github.com
Allocate once: the heap is off limits after startup. github.com
Assert heavily: aim for two or more assertions per function, and crash on corrupt state. Real-world failures are different and must be handled. github.com
Keep functions small: 70 lines is the ceiling. Branching stays in the parent and loops go in helpers. github.com
Batch work: your program sets the pace, not incoming events. github.com

What that means on Unix

Event loop: Use one thread and a fixed-size submission queue. TigerBeetle hides io_uring and kqueue behind one completion-style interface. tigerbeetle.com
Memory: Size pools from explicit limits such as connections × messages, and turn away clients beyond the cap. Linux may still overcommit, so touch or lock pages at startup. mlockall pins current and future mappings, but the OOM killer can still end your process. tigerbeetle man7.org
fsync: Don't just retry it. Researchers found ext4, XFS and Btrfs all mark pages clean after a failure, so a second call can falsely succeed. Stop and recover from a log or replica. Rewriting the data first is possible, but laborious. par.nsf.gov lore.kernel.org
New files: The parent directory needs its own fsync. man7.org
close: Check the result, but never retry on Linux, where the descriptor is already gone. HP-UX behaves differently. man7.org
Signals: Turn them into queued events. Linux's signalfd lets you block signals and poll for them; kqueue has a similar filter. SIGSEGV still needs a handler. man7.org
EINTR and short reads or writes: These are normal operating conditions, so handle them in bounded loops rather than asserting.
Integer sizes: The guide prefers u32 to usize, but syscalls use size_t. Range-check and convert at the boundary. github.com

Where to be careful

Assertions in production are debated. NASA's version lets performance-critical code switch them off after testing, while Tiger Style advocates keep them running. In C, NDEBUG removes assert, so define your own macro. Crashing is also only safe if something restarts and recovers the process. spinroot.com ratfactor
Static allocation needs bounded inputs. It suits servers and daemons. Compilers are a poor fit because their inputs have no natural cap. matklad.github.io
Zero dependencies is a context-specific choice. I'd adopt it last, and never for cryptography.

For an existing C or Rust codebase, I'd start with explicit limits, checked errors and production assertions, then move to static allocation. I couldn't open TigerBeetle's Linux I/O source, so I haven't checked how its code handles these cases.

