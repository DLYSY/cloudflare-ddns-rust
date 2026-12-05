FROM alpine:3.23 AS ca
RUN apk add --no-cache ca-certificates

FROM scratch
COPY --from=ca /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt

ADD ./target/x86_64-unknown-linux-musl/release/ddns_rust /app/ddns_rust

ENTRYPOINT ["/app/ddns_rust", "run", "--loops", "--stdout-only"]