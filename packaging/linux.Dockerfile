# The system that packaging/linux-old.sh builds the Linux player on. What
# is built here needs no newer C library than that of 2014 and runs on all later
# ones. The player itself needs Debian 8 or Ubuntu 16.04, see linux.py. The image
# has versions for amd64 and arm64.
FROM ubuntu:14.04@sha256:64483f3496c1373bfd55348e88694d1c4d0c9b660dee6bfef5e12f43b9933b30
# The updates for paying customers are not needed.
RUN rm -f /etc/apt/sources.list.d/*esm* && apt-get update -q && DEBIAN_FRONTEND=noninteractive apt-get install -qy --no-install-recommends \
    gcc g++ make cmake3 pkg-config wget libglib2.0-dev libexpat1 libxml2 \
    libx11-dev libxext-dev libxcursor-dev libxi-dev libxrandr-dev libxss-dev libxfixes-dev libxrender-dev \
    libasound2-dev libpulse-dev libdbus-1-dev libudev-dev \
    libgl1-mesa-dev libegl1-mesa-dev libgles2-mesa-dev
# SDL needs a newer Wayland to build its part for it. These are from Ubuntu
# 20.04 and only unpacked. The player looks for the libraries when it starts and
# uses X11 without them.
COPY linux-wayland.sha256 /tmp/
RUN cd /tmp && arch=$(dpkg --print-architecture) && \
    if [ $arch = amd64 ]; then from=http://archive.ubuntu.com/ubuntu; else from=http://ports.ubuntu.com/ubuntu-ports; fi && \
    grep "_$arch.deb" linux-wayland.sha256 | sed 's, .*/, ,;s, ,  ,' > sums && \
    grep "_$arch.deb" linux-wayland.sha256 | while read sum file; do wget -q "$from/$file" || exit 1; done && \
    sha256sum -c sums && for file in *.deb; do dpkg -x $file / || exit 1; done && rm *.deb
