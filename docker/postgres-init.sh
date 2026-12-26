#!/bin/sh
# Runs once, when the PostgreSQL data directory is first created. Ferrisflow connects as its own
# role, which owns its database and nothing else and is not a superuser. SQL that workflows write
# themselves runs as a third role, to which Ferrisflow grants only the tables they may use.
set -eu
psql -v ON_ERROR_STOP=1 -v password="$FERRISFLOW_DB_PASSWORD" \
  -v workflow_password="$FERRISFLOW_WORKFLOW_DB_PASSWORD" --username "$POSTGRES_USER" --dbname postgres <<'SQL'
CREATE ROLE ferrisflow LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE PASSWORD :'password';
CREATE ROLE ferrisflow_workflow LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE PASSWORD :'workflow_password';
CREATE DATABASE ferrisflow OWNER ferrisflow;
SQL
