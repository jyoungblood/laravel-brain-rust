#!/usr/bin/env python3
"""Create and remove only a uniquely named test database/role on an opted-in server."""
import argparse, json, os, secrets, subprocess, tempfile
from pathlib import Path
from urllib.parse import urlsplit, urlunsplit, quote
parser = argparse.ArgumentParser()
parser.add_argument('--psql', type=Path, required=True)
parser.add_argument('--admin-url-env', default='BRAIN_TEST_POSTGRES_ADMIN_URL')
args = parser.parse_args()
root = Path(__file__).resolve().parent.parent
admin = os.environ[args.admin_url_env]
name = 'brain_test_' + secrets.token_hex(6)
reader = name + '_reader'
password = secrets.token_hex(24)
parts = urlsplit(admin)
def sql(query, database=None):
    url = admin if database is None else urlunsplit((parts.scheme,parts.netloc,'/'+database,parts.query,''))
    return subprocess.check_output([str(args.psql),'--no-psqlrc','--quiet','--tuples-only','--no-align','--set','ON_ERROR_STOP=1','--dbname',url],input=query,text=True)
created_db = created_role = False
try:
    print('PostgreSQL fixture server:', sql('SHOW server_version;').strip(), flush=True)
    sql(f'CREATE DATABASE {name};'); created_db = True
    sql(f"CREATE ROLE {reader} LOGIN PASSWORD '{password}';"); created_role = True
    sql(f"ALTER ROLE {reader} SET default_transaction_read_only = on;")
    sql(f"""
CREATE TABLE users (tenant_id INTEGER NOT NULL, id INTEGER GENERATED ALWAYS AS IDENTITY, email TEXT NOT NULL DEFAULT 'fixture@example.test', PRIMARY KEY (tenant_id,id));
CREATE UNIQUE INDEX users_email ON users(email);
CREATE INDEX users_email_lower ON users(lower(email));
CREATE INDEX users_partial ON users(tenant_id) WHERE tenant_id > 0;
CREATE INDEX users_covering ON users(id) INCLUDE(email);
CREATE TABLE posts (id BIGSERIAL PRIMARY KEY, tenant_id INTEGER NOT NULL, user_id INTEGER NOT NULL, title TEXT, CONSTRAINT posts_user FOREIGN KEY(tenant_id,user_id) REFERENCES users(tenant_id,id) ON DELETE CASCADE);
CREATE INDEX posts_owner ON posts(tenant_id,user_id);
INSERT INTO users(tenant_id) VALUES(1);
GRANT CONNECT ON DATABASE {name} TO {reader};
GRANT USAGE ON SCHEMA public TO {reader};
GRANT SELECT ON ALL TABLES IN SCHEMA public TO {reader};
""", name)
    host = parts.hostname or '127.0.0.1'
    authority = quote(reader)+':'+quote(password)+'@'+host+(':'+str(parts.port) if parts.port else '')
    url = urlunsplit(('postgresql',authority,'/'+name,parts.query,''))
    with tempfile.TemporaryDirectory(prefix='brain-pg-',dir='/tmp') as directory:
        output = Path(directory)/'catalogue.json'
        env = dict(os.environ,BRAIN_TEST_DATABASE_URL=url)
        subprocess.run(['cargo','run','--offline','--features','database','--','catalogue','--database-url-env','BRAIN_TEST_DATABASE_URL','--output',str(output)],cwd=root,env=env,check=True)
        c = json.loads(output.read_text())
        assert c['driver'] == 'postgres'
        assert set(c['tables']) == {'users','posts'}
        users,posts = c['tables']['users'],c['tables']['posts']
        assert users['schema']['columns'][1]['autoIncrement'] is True
        assert users['schema']['columns'][2]['nullable'] is False
        assert any(i['primary'] and i['columns']==['tenant_id','id'] for i in users['schema']['indexes'])
        assert any(i['columns']==['email'] and i['unique'] for i in users['schema']['indexes'])
        assert any(i['columns']==[None] for i in users['schema']['indexes'])
        assert any(i['name']=='users_partial' and i['partial'] for i in users['schema']['indexes'])
        assert any(i['name']=='users_covering' and i['columns']==['id'] for i in users['schema']['indexes'])
        fk=posts['schema']['foreignKeys'][0]
        assert fk['columns']==['tenant_id','user_id'] and fk['foreignColumns']==['tenant_id','id'] and fk['onDelete']=='CASCADE'
        assert posts['schema']['columns'][0]['autoIncrement'] is True
        assert users['stats']['totalBytes'] is not None and users['stats']['rowsEstimated'] is True
        assert sql('SELECT count(*) FROM users;',name).strip()=='1'
        print('PostgreSQL: read-only schema/index/composite-FK/identity/serial/statistics checks passed',flush=True)
finally:
    if created_db: sql(f'DROP DATABASE {name};')
    if created_role: sql(f'DROP ROLE {reader};')
    print('Removed PostgreSQL fixture database and role',flush=True)
