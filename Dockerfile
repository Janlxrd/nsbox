# syntax=docker/dockerfile:1
FROM rust:1-slim-bookworm as server

WORKDIR /src

COPY Cargo.toml Cargo.lock ./
COPY src/ src/
RUN target="$(uname -m)-unknown-linux-musl" \
    && rustup target add "$target" \
    && cargo build --release --locked --target "$target" \
    && mkdir /out \
    && cp "target/$target/release/nsbox" "target/$target/release/language_runner" /out/

# ------------------------------------------------------------------------------
FROM python:3.11-slim-buster as builder

WORKDIR /nsjail

RUN sed -i -e '/buster-updates/d' -e 's/deb.debian.org\|security.debian.org/archive.debian.org/' /etc/apt/sources.list \
    && apt-get -y -o Acquire::Check-Valid-Until=false update \
    && apt-get install -y \
        bison=2:3.3.* \
        flex=2.6.* \
        g++=4:8.3.* \
        gcc=4:8.3.* \
        git=1:2.20.* \
        libprotobuf-dev=3.6.* \
        libnl-route-3-dev=3.4.* \
        make=4.2.* \
        pkg-config=0.29-6 \
        protobuf-compiler=3.6.*
RUN git clone -b master --single-branch https://github.com/google/nsjail.git . \
    && git checkout dccf911fd2659e7b08ce9507c25b2b38ec2c5800
RUN make

# ------------------------------------------------------------------------------
FROM python:3.11-slim-buster

ENV PATH=/root/.local/bin:$PATH \
    PIP_DISABLE_PIP_VERSION_CHECK=1 \
    PIP_USER=1

RUN sed -i -e '/buster-updates/d' -e 's/deb.debian.org\|security.debian.org/archive.debian.org/' /etc/apt/sources.list \
    && apt-get -y -o Acquire::Check-Valid-Until=false update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y \
        bash \
        cargo \
        default-jdk \
        gcc=4:8.3.* \
        g++=4:8.3.* \
        golang-go \
        git=1:2.20.* \
        libnl-route-3-200=3.4.* \
        libprotobuf17=3.6.* \
        lua5.3 \
        mono-complete \
        nodejs \
        perl \
        php-cli \
        ruby \
        rustc \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /nsjail/nsjail /usr/sbin/
RUN chmod +x /usr/sbin/nsjail

COPY --from=server /out/nsbox /usr/local/bin/
COPY --from=server /out/language_runner /nsbox/bin/
COPY config/ /nsbox/config/

WORKDIR /nsbox
EXPOSE 8060

ENTRYPOINT ["nsbox"]
