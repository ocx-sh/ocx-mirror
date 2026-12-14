# Dockerfile for a Docker container action (GHA-UNIT-15, GHA-PIN-04).
# Replace the zeros with the base image digest before you build:
#   docker buildx imagetools inspect alpine:3.22    (read the Digest: line; take it from the registry, never from memory)
# Keep the tag beside the digest so a reader sees the version. A tag alone moves (GHA-PIN-04).
FROM alpine:3.22@sha256:0000000000000000000000000000000000000000000000000000000000000000 AS build
# A builder stage may set USER and WORKDIR. The final stage may not.
WORKDIR /build
COPY entrypoint.sh /build/entrypoint.sh
RUN chmod 0755 /build/entrypoint.sh

FROM alpine:3.22@sha256:0000000000000000000000000000000000000000000000000000000000000000
# The final stage sets no USER (GITHUB_WORKSPACE becomes unreadable) and no WORKDIR (GitHub mounts the workspace and sets the working directory) (GHA-UNIT-15).
COPY --from=build /build/entrypoint.sh /entrypoint.sh
# A wrapper script is the entrypoint, because exec-form args get no shell expansion (GHA-UNIT-15).
ENTRYPOINT ["/entrypoint.sh"]
