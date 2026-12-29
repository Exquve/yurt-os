#!/usr/bin/perl
# Plays a YouTube video in a throwaway Chrome profile and reports what decoded it, dropped
# frames, CPU use and errors. Needs only Perl and Chrome. Leaves other Chrome windows alone.
# Usage: youtube.pl default|gpu|cpu [seconds] [quality] [video id]
use strict; use warnings; use IO::Socket::INET; use IO::Select; use File::Temp 'tempdir'; use Time::HiRes qw(time sleep);
my ($mode, $secs, $q, $vid) = (@ARGV, (undef) x 4); $secs ||= 45; $q ||= 'hd720'; $vid ||= 'aqz-KE-bpKQ';
my %flags = (default => [], gpu => ['--enable-features=AcceleratedVideoDecodeLinuxGL'], cpu => ['--disable-accelerated-video-decode']);
die "Usage: youtube.pl default|gpu|cpu [seconds] [quality] [video id]\n" unless $mode && $flags{$mode} && $vid =~ /^[\w-]+$/ && $q =~ /^\w+$/;
my $bin = $ENV{CHROME} || 'google-chrome-stable'; my $dir = tempdir("yurt-yt-XXXX", TMPDIR => 1, CLEANUP => 1); my $port = 9300 + $$ % 500;
# DOH=https://dns.google/dns-query makes only this Chrome use another DNS server than the system
if (my $doh = $ENV{DOH}) { mkdir "$dir/profile"; open my $f, '>', "$dir/profile/Local State"; print $f qq({"dns_over_https":{"mode":"secure","templates":"$doh"}}); close $f }
my $pid = fork // die; if (!$pid) { setpgrp; open STDOUT, '>', "$dir/log"; open STDERR, '>&', \*STDOUT;
  exec $bin, '--no-first-run', "--user-data-dir=$dir/profile", "--remote-debugging-port=$port", '--autoplay-policy=no-user-gesture-required', '--enable-logging=stderr',
    @{$flags{$mode}}, split(' ', $ENV{CHROME_ARGS} // '--ozone-platform=wayland'), 'about:blank' or exit 1 }
sub finish { kill 'TERM', -$pid; for (1..20) { last if waitpid($pid, 1); sleep .3 } kill 'KILL', -$pid; sleep .5 }
$SIG{INT} = $SIG{TERM} = sub { finish(); exit 1 };
my $ws; for (1..90) { sleep 1; my $h = IO::Socket::INET->new(PeerAddr => "127.0.0.1:$port", Timeout => 3) or next;
  print $h "GET /json/list HTTP/1.1\r\nHost: 127.0.0.1:$port\r\nConnection: close\r\n\r\n"; my $b = '';
  while (IO::Select->new($h)->can_read(2)) { sysread($h, $b, 65536, length $b) or last }
  if ($b =~ m{ws://[^/"]+(/devtools/page/[^"]+)}) { $ws = $1; last } }
if (!$ws) { finish(); die "Chrome did not start\n" }
my $s = IO::Socket::INET->new("127.0.0.1:$port") or die; binmode $s;
print $s "GET $ws HTTP/1.1\r\nHost: 127.0.0.1:$port\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"; $s->flush;
my ($buf, $id, %got, %media, @errs, %url, %net, @bad) = ('', 0); my $start = time;
sub fill { IO::Select->new($s)->can_read($_[0]) ? sysread($s, $buf, 1 << 20, length $buf) : 0 }
fill(5) until $buf =~ s/^.*?\r\n\r\n//s;
sub take { my $m = shift; $got{$1} = $m if $m =~ /^\{"id":(\d+)/;
  if ($m =~ /"Media\.playerPropertiesChanged"/) { $media{$1} = $2 while $m =~ /"name":"(kVideoDecoderName|kIsPlatformVideoDecoder|kResolution|kAudioDecoderName)","value":"((?:[^"\\]|\\.)*)"/g }
  # network: only host and path are kept, because the rest of these addresses identifies the viewer
  if ($m =~ /"Network\.requestWillBeSent"/ && $m =~ /"requestId":"([^"]+)"/) { my $r = $1; $url{$r} = "$1" if $m =~ m{"request":\{"url":"https?://([^"?]+)} }
  if ($m =~ /"Network\.responseReceived"/ && $m =~ /"requestId":"([^"]+)".*?"status":(\d+)/) { my ($u, $c) = ($url{$1} // '?', $2); (my $h = $u) =~ s{^[^/]*(googlevideo\.com/\w+).*}{$1};
    $h =~ s{^(.{90}).*}{$1}; $net{"$c $h"}++ if $h =~ /googlevideo|youtubei|jnn-pa|att/; push @bad, sprintf('%.0fs HTTP %d %s', time - $start, $c, $h) if $c >= 400 && @bad < 25 }
  if ($m =~ /"Network\.loadingFailed"/ && $m =~ /"requestId":"([^"]+)"/) { my $u = substr $url{$1} // '?', 0, 90; my ($e) = $m =~ /"errorText":"([^"]*)"/; push @bad, sprintf('%.0fs failed %s %s', time - $start, $e, $u) if @bad < 25 && $m !~ /ERR_ABORTED/ }
  if ($m =~ /"Runtime\.exceptionThrown"/ && @bad < 25) { my ($e) = $m =~ /"description":"((?:[^"\\]|\\.){0,160})/; push @bad, sprintf('%.0fs script error %s', time - $start, $e // '?') }
  push @errs, substr($m, 0, 700) if $m =~ /"Media\.playerErrorsRaised"/ || ($m =~ /"Media\.playerMessagesLogged"/ && $m =~ /"level":"error"/) }
sub pump { my $end = time + $_[0]; while (1) {
  while (length $buf >= 2) { my $l = ord(substr $buf, 1, 1) & 127; my $o = 2;
    if ($l == 126) { last if length $buf < 4; $l = unpack 'n', substr $buf, 2, 2; $o = 4 } elsif ($l == 127) { last if length $buf < 10; $l = unpack 'Q>', substr $buf, 2, 8; $o = 10 }
    last if length $buf < $o + $l; my $m = substr $buf, $o, $l; substr($buf, 0, $o + $l) = ''; take($m) }
  return if ($_[1] && $got{$_[1]}) || time >= $end; my $t = $end - time; fill($t > .5 ? .5 : $t) } }
sub cdp { my ($method, $params) = @_; my $i = ++$id; my $m = qq({"id":$i,"method":"$method","params":$params}); my $l = length $m;
  syswrite $s, "\x81" . ($l < 126 ? chr(128 | $l) : chr(254) . pack 'n', $l) . "\0\0\0\0$m"; pump(20, $i); $got{$i} // '' }
sub js { my $r = cdp('Runtime.evaluate', qq({"returnByValue":true,"expression":"$_[0]"})); $r =~ /"value":"((?:[^"\\]|\\.)*)"/ ? $1 =~ s/\\"/"/gr : "no answer: " . substr $r, 0, 200 }
sub cpu { open my $f, '<', '/proc/stat'; my @c = split ' ', <$f>; my $t = 0; $t += $_ for @c[1..8]; ($t, $c[4] + $c[5]) }
cdp($_, '{}') for 'Media.enable', 'Page.enable', 'Network.enable', 'Runtime.enable'; cdp('Page.navigate', qq({"url":"https://www.youtube.com/watch?v=$vid"})); pump(12);
js("(()=>{const p=document.getElementById('movie_player');if(!p||!p.setVolume)return 'no player';p.setVolume(10);p.setPlaybackQualityRange('$q','$q');p.playVideo();return 'ok'})()"); pump(8);
my $stat = "(()=>{const p=document.getElementById('movie_player'),v=document.querySelector('video'),e=document.querySelector('.ytp-error');if(!v)return 'no video: '+document.title;const k=v.getVideoPlaybackQuality(),n=p.getStatsForNerds?p.getStatsForNerds():{};return ['time='+v.currentTime.toFixed(1),'quality='+p.getPlaybackQuality(),'size='+v.videoWidth+'x'+v.videoHeight,'frames='+k.totalVideoFrames,'dropped='+k.droppedVideoFrames,'paused='+v.paused,'ad='+p.classList.contains('ad-showing'),'codecs='+(n.codecs||'?'),'mediaerror='+(v.error?v.error.code+' '+v.error.message:'none'),'pageerror='+(e?e.innerText.slice(0,120).split(String.fromCharCode(10)).join(' '):'none')].join(' | ')})()";
print "mode: $mode, wanted quality: $q\n"; my ($t0, $i0) = cpu();
for (1 .. int($secs / 15) || 1) { pump(15); printf "%.0fs %s\n", time - $start, js($stat) }
my ($t1, $i1) = cpu(); printf "CPU: %d%% of all cores\n", 100 * (1 - ($i1 - $i0) / ($t1 - $t0));
print "$_: $media{$_}\n" for sort keys %media; print "media error: $_\n" for @errs; print "net: $net{$_} x $_\n" for sort keys %net; print "problem: $_\n" for @bad; finish();
open my $f, '<', "$dir/log"; my %seen; while (<$f>) { print "log: ", substr($_, 0, 260) =~ s/\n?$/\n/r if /vaapi|decod|gpu process|GL_|audio/i && !$seen{s/^\[[^\]]*\]//r}++ && keys %seen < 15 }
