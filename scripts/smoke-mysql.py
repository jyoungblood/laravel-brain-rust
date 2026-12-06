#!/usr/bin/env python3
"""Start an isolated socket-only MySQL fixture; never use application DB settings."""
import argparse, json, os, subprocess, tempfile, time
from pathlib import Path
from urllib.parse import urlencode
parser = argparse.ArgumentParser()
parser.add_argument('--mysql-bin', type=Path, required=True)
args = parser.parse_args()
bin_dir = args.mysql_bin.resolve()
root = Path(__file__).resolve().parent.parent
with tempfile.TemporaryDirectory(prefix='brain-mysql-', dir='/tmp') as directory:
    tmp = Path(directory)
    common = [str(bin_dir / 'mysqld'), '--no-defaults', f'--basedir={bin_dir.parent}', f'--datadir={tmp / "data"}']
    subprocess.run(common + ['--initialize-insecure', f'--log-error={tmp / "init.log"}'], check=True, timeout=60)
    with (tmp / 'server.stdout').open('w') as log:
        server = subprocess.Popen(common + ['--skip-networking', '--mysqlx=OFF', f'--socket={tmp / "mysql.sock"}', f'--pid-file={tmp / "mysql.pid"}', f'--log-error={tmp / "server.log"}'], stdout=log, stderr=log)
        try:
            client = [str(bin_dir / 'mysql'), '--no-defaults', '--protocol=socket', f'--socket={tmp / "mysql.sock"}', '--user=root', '--batch', '--skip-column-names']
            for _ in range(120):
                if server.poll() is not None:
                    raise RuntimeError((tmp / 'server.log').read_text())
                if subprocess.run(client + ['-e', 'SELECT 1'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode == 0:
                    break
                time.sleep(.25)
            else:
                raise RuntimeError('Temporary MySQL did not start within 30 seconds')
            subprocess.run(client, input="""
CREATE DATABASE brain_fixture;
USE brain_fixture;
CREATE TABLE users (id BIGINT PRIMARY KEY AUTO_INCREMENT, email VARCHAR(255) NOT NULL UNIQUE);
CREATE TABLE posts (id BIGINT PRIMARY KEY, user_id BIGINT NOT NULL, title TEXT, CONSTRAINT posts_user FOREIGN KEY(user_id) REFERENCES users(id) ON DELETE CASCADE);
INSERT INTO users(email) VALUES ('fixture@example.test');
CREATE USER 'brain_reader'@'localhost';
GRANT SELECT ON brain_fixture.* TO 'brain_reader'@'localhost';
""", text=True, check=True)
            env = dict(os.environ, BRAIN_TEST_DATABASE_URL='mysql://brain_reader@localhost/brain_fixture?' + urlencode({'socket': str(tmp / 'mysql.sock'), 'ssl-mode': 'disabled'}))
            output = tmp / 'catalogue.json'
            subprocess.run(['cargo','run','--offline','--features','database','--','catalogue','--database-url-env','BRAIN_TEST_DATABASE_URL','--output',str(output)],cwd=root,env=env,check=True)
            c = json.loads(output.read_text())
            assert c['driver'] == 'mysql'
            assert set(c['tables']) == {'users','posts'}
            users, posts = c['tables']['users'], c['tables']['posts']
            assert users['schema']['columns'][0]['autoIncrement'] is True
            assert users['schema']['columns'][1]['nullable'] is False
            assert any(i['columns'] == ['email'] and i['unique'] for i in users['schema']['indexes'])
            assert posts['schema']['foreignKeys'][0]['columns'] == ['user_id']
            assert posts['schema']['foreignKeys'][0]['onDelete'] == 'CASCADE'
            assert users['stats']['tableBytes'] is not None
            assert subprocess.check_output(client + ['-e','SELECT COUNT(*) FROM brain_fixture.users'],text=True).strip() == '1'
            print('MySQL catalogue: isolated socket-only fixture, read-only scanner user, schema/index/FK/stats and unchanged-data checks passed')
        finally:
            server.terminate()
            try:
                server.wait(timeout=15)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait()
