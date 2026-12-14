FROM example/builder:1.0 AS build
USER builder
WORKDIR /src
RUN make

FROM example/runtime:1.0
COPY --from=build /src/out /usr/local/bin/run
ENTRYPOINT ["/usr/local/bin/run"]
USER root
