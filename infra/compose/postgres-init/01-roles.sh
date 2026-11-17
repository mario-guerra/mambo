#!/bin/sh
set -eu

psql --set=ON_ERROR_STOP=1 \
  --set=migrate_password="$FACTORY_MIGRATE_PASSWORD" \
  --set=writer_password="$FACTORY_WRITER_PASSWORD" \
  --username="$POSTGRES_USER" \
  --dbname="$POSTGRES_DB" <<'SQL'
CREATE ROLE factory_migrate LOGIN PASSWORD :'migrate_password';
CREATE ROLE factory_writer LOGIN PASSWORD :'writer_password';
SQL
