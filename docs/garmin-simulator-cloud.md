# Running the Connect IQ simulator in a cloud session

Works on Ubuntu 24.04 containers, which lack the 22.04 libraries the simulator links against (`libwebkit2gtk-4.0`, `libsoup-2.4`, `libsecret`). Needs `GARMIN_USERNAME` and `GARMIN_PASSWORD` in the environment.

1. Build the SDK manager from source (running its `install.sh` is blocked): `git clone --branch v0.8.4 https://github.com/lindell/connect-iq-sdk-manager-cli`, then `go build -o /tmp/ciq-bin/connect-iq-sdk-manager .`
2. `agreement view`, `agreement accept --agreement-hash=<hash>`, `login`, `sdk set 9.2.0`, `device download -d <device> --include-fonts` (fonts are required or the simulator crashes).
3. Fetch the jammy libraries without installing them: write a throwaway apt config (own `Dir::State`, `Dir::Cache`, empty `Dir::State::status`, a `deb [trusted=yes] http://archive.ubuntu.com/ubuntu jammy main universe` source), run `apt-get install --download-only libwebkit2gtk-4.0-37 libsoup2.4-1 libsecret-1-0 libjavascriptcoregtk-4.0-18`, then `dpkg-deb -x` every `.deb` except libc/libgcc/libstdc++ into `/opt/jammy-root`. A chroot doesn't work here (the extraction mangles symlinks).
4. `apt-get install libpcre3 xvfb xdotool`.
5. Start a display and the simulator: `Xvfb :99 -screen 0 1000x900x24 &`, then with `DISPLAY=:99` and `LD_LIBRARY_PATH=/opt/jammy-root/usr/lib/x86_64-linux-gnu:/opt/jammy-root/lib/x86_64-linux-gnu` run `connectiq &`.
6. Build with a throwaway key (`monkeyc -d <device> -f monkey.jungle -o app.prg -y key.der -w`) and run `monkeydo app.prg <device>`.
7. Click through the "Garmin Connect credentials" dialog with `xdotool` (Cancel is fine), screenshot with `import -window root shot.png`.

If a rebuilt app seems unchanged, restart `connectiq` as well as `monkeydo`.
