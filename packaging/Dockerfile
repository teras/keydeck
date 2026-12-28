# Over the image that Ialos's own programs are built in (scripts/linux.Dockerfile: glibc 2.28), for the binary to run on every later system.
FROM ialos-linux
RUN dnf -y -q install git systemd-devel && dnf clean all
ARG USER_ID=1000
ARG GROUP_ID=1000
RUN groupadd -g ${GROUP_ID} builder && useradd -m -u ${USER_ID} -g builder builder
USER builder
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
ENV PATH="/home/builder/.cargo/bin:${PATH}"
WORKDIR /work/Rust/keydeck
