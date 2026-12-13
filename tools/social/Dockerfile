# SAGE social poster (tools/social/poster.py, docs/SOCIAL.md): a small image that runs the
# poster once and exits, for a Kubernetes CronJob.
#
#   docker build -t sage-social tools/social
#   docker run --rm sage-social run                      # dry run: prints what it would post
#   docker run --rm -v sage-social-state:/state --env-file social.env sage-social run --live
#
# Standard library only; tzdata for America/Chicago (the slim image has no zoneinfo files).
# Runs as an unprivileged user; the state file (what was posted) lives in /state.
FROM python:3.12.8-slim-bookworm

RUN pip install --no-cache-dir tzdata==2024.2 \
 && useradd --uid 10001 --no-create-home --shell /usr/sbin/nologin sage \
 && mkdir /state && chown sage /state

WORKDIR /app
COPY observatory.py text.py compose.py backends.py verify.py poster.py ./

USER 10001
ENV SAGE_SOCIAL_STATE=/state/sage-social-state.json \
    PYTHONDONTWRITEBYTECODE=1 \
    PYTHONUNBUFFERED=1
ENTRYPOINT ["python3", "/app/poster.py"]
CMD ["run"]
