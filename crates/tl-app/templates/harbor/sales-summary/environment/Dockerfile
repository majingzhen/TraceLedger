FROM python:3.13-slim@sha256:8ecf205d1da0963036b80808e1d91b2a92c6eb305ecf9e663b5b4934e33d0f1f
RUN pip install --no-cache-dir --disable-pip-version-check --only-binary=:all: openpyxl==3.1.5 et-xmlfile==2.0.0
RUN sed -i 's|http://deb.debian.org|https://deb.debian.org|g' /etc/apt/sources.list.d/debian.sources \
    && apt-get update && apt-get install -y --no-install-recommends tmux \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /work
RUN useradd -m worker && mkdir input output && chown worker output
COPY --chmod=0444 input/订单.xlsx /work/input/订单.xlsx
