dnf install -y -q unzip findutils >/dev/null 2>&1
cd /tmp && unzip -q /dist/thalia-0.1.0-linux-x86_64.zip
find /tmp/thalia -type f \( -name '*.so*' -o -name beam.smp -o -name erlexec -o -name 'inet_gethost' -o -name 'erl_child_setup' -o -name ffmpeg \) | while read f; do
  ldd "$f" 2>/dev/null | grep "not found" | sed "s|^|$f: |"
done | sort -u
