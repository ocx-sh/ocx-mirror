FROM example/builder:1.0 AS build
USER builder
WORKDIR /src
RUN make

FROM example/runtime:1.0
user nobody
WORKDIR /app
COPY --from=build /src/out /app
ENTRYPOINT ["/app/run"]
