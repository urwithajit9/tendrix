# The backup service: pg_dump from the same TimescaleDB image the database
# runs (so the client is never older than the server), plus openssl to
# encrypt and rclone to ship off-site (vendor-neutral: S3-compatible, SFTP,
# WebDAV, a local path ... whatever `rclone` speaks).
FROM timescale/timescaledb:2.18.2-pg16
RUN apk add --no-cache openssl rclone
COPY backup.sh restore-test.sh /usr/local/bin/
RUN chmod +x /usr/local/bin/backup.sh /usr/local/bin/restore-test.sh
RUN mkdir -p /backups && chown 10001 /backups
# Same uid as the Canopy services: the CA files are 0600 and owned by it.
USER 10001
ENV HOME=/tmp
CMD ["backup.sh", "loop"]
