FROM docker:29-cli AS client
FROM python:3.13-slim
COPY --from=client /usr/local/bin/docker /usr/local/bin/docker
COPY --from=client /usr/local/libexec/docker/cli-plugins/docker-buildx /usr/local/libexec/docker/cli-plugins/docker-buildx
COPY --from=client /usr/local/libexec/docker/cli-plugins/docker-compose /usr/local/libexec/docker/cli-plugins/docker-compose
ENV HARBOR_TELEMETRY=0 LITELLM_LOCAL_MODEL_COST_MAP=True DO_NOT_TRACK=1
RUN pip install --no-cache-dir --disable-pip-version-check --only-binary=:all: harbor==0.32.0
WORKDIR /job
COPY negative.py evaluate.py /opt/traceledger/
ENV PYTHONPATH=/opt/traceledger PYTHONDONTWRITEBYTECODE=1
