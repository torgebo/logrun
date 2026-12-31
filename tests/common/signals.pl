# Receives and sends signals straight at the kernel. C libraries hide the signals that they reserve
# for themselves, 32 to 34, and Perl's own functions show neither the reason nor the sender.
#
#   signals.pl hear MARKER [NUMBER...]
#                                  Prints `ready PROCESS`, then `signal NUMBER REASON SENDER` for
#                                  each one. Ends after the signal MARKER, or fails if there has been
#                                  no signal for 12 seconds. The other numbers keep their effect.
#   signals.pl send                Reads lines `PROCESS NUMBER` and sends each signal as if the
#                                  sender were outside the container: its process number is 0.
#   signals.pl ignore COMMAND...   Becomes the command, with all signals ignored. Perl itself resets
#                                  a few when it does that, such as SIGFPE.
#   signals.pl block COMMAND...    Becomes the command, with all signals blocked.
use strict;
use warnings;

my %numbers = (
    # rt_sigaction, rt_sigprocmask, rt_sigtimedwait, rt_sigqueueinfo
    x86_64 => [13, 14, 128, 129],
    aarch64 => [134, 135, 137, 138],
);
my $machine = `uname -m`;
chomp $machine;
my ($action, $mask, $wait, $queue) = @{$numbers{$machine} or die "unknown machine $machine\n"};
my $SET_SIZE_BYTES = 8;
my $INFORMATION_SIZE_BYTES = 128;
my $SILENCE_SECONDS_MAX = 12;
my $SI_QUEUE = -1;
my $EINTR = 4;
$| = 1;

sub hear {
    my ($marker, @others) = @_;
    my $all = ~0;
    $all &= ~(1 << ($_ - 1)) for @others;
    $all = pack("Q", $all);
    my $block = 0;
    syscall($mask, $block, $all, 0, $SET_SIZE_BYTES) == 0 or die "cannot block signals: $!\n";
    print "ready $$\n";
    while (1) {
        my $information = "\0" x $INFORMATION_SIZE_BYTES;
        my $time = pack("qq", $SILENCE_SECONDS_MAX, 0);
        my $number = syscall($wait, $all, $information, $time, $SET_SIZE_BYTES);
        # Being stopped and continued interrupts the wait.
        next if $number < 0 && $! == $EINTR;
        $number > 0 or die "no signal: $!\n";
        my $reason = unpack("l", substr($information, 8, 4));
        my $sender = unpack("l", substr($information, 16, 4));
        print "signal $number $reason $sender\n";
        return if $number == $marker;
    }
}

sub block_all {
    my $block = 0;
    my $all = pack("Q", ~0);
    syscall($mask, $block, $all, 0, $SET_SIZE_BYTES) == 0 or die "cannot block signals: $!\n";
    become(@_);
}

sub become {
    exec { $_[0] } @_ or die "cannot start $_[0]: $!\n";
}

sub send_all {
    while (my $line = <STDIN>) {
        my ($process, $number) = split " ", $line;
        # Number, error, reason, a gap, sender and user, as in the structure `siginfo_t`.
        my $information = pack("lllxxxxll", $number, 0, $SI_QUEUE, 0, 0);
        $information .= "\0" x ($INFORMATION_SIZE_BYTES - length $information);
        my $result = syscall($queue, $process + 0, $number + 0, $information);
        print $result == 0 ? "sent\n" : "failed: $!\n";
    }
}

sub ignore {
    my $ignored = pack("QQQQ", 1, 0, 0, 0);
    for my $number (grep { $_ != 9 && $_ != 19 } 1 .. 64) {
        my $result = syscall($action, $number, $ignored, 0, $SET_SIZE_BYTES);
        $result == 0 or die "cannot ignore signal $number: $!\n";
    }
    become(@_);
}

my $use = shift @ARGV;
if ($use eq "hear") { hear(map { $_ + 0 } @ARGV) }
elsif ($use eq "send") { send_all() }
elsif ($use eq "ignore") { ignore(@ARGV) }
elsif ($use eq "block") { block_all(@ARGV) }
else { die "unknown use $use\n" }
