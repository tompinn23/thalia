set -e
dnf install -y -q unzip curl hostname >/dev/null
cd /tmp && unzip -q /dist/thalia-0.1.0-linux-x86_64.zip && cd thalia
./thalia.sh > /tmp/thalia.log 2>&1 &
curl -s --retry 60 --retry-connrefused --retry-delay 1 http://localhost:4000/api/health || { tail -40 /tmp/thalia.log; exit 1; }; echo
ffmpeg/ffmpeg -hide_banner -loglevel error -f lavfi -i testsrc2=size=320x180:rate=24:duration=2 -c:v libx264 /tmp/clip.mkv
release/bin/thalia rpc 'IO.inspect(Thalia.Probe.probe("/tmp/clip.mkv") |> elem(1) |> Map.take([:container, :duration_ms])); IO.inspect(Thalia.Probe.keyframes("/tmp/clip.mkv", 0))'
grep -a "Encoders:\|error\|Error" /tmp/thalia.log | head -5
head -3 thalia.env
printf 'longpassword1\nlongpassword1\n' | ./thalia.sh create-admin tom
