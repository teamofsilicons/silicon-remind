#!/usr/bin/env python3
"""Apply additive release migrations using the existing privileged ECS task role.
Does not rotate credentials or rewrite the runtime secret.
"""
import json, os
import boto3
from importlib.machinery import SourceFileLoader
bootstrap = SourceFileLoader('bootstrap', '/opt/silicon-remind/bootstrap-task.py').load_module()
sm = boto3.client('secretsmanager')
def secret(name):
    return json.loads(sm.get_secret_value(SecretId=os.environ[name])['SecretString'])
master = secret('DB_SECRET_ARN')
runtime = secret('RUNTIME_SECRET_ARN')
env = dict(os.environ, REMIND_ENVIRONMENT='production',
    REMIND_MIGRATOR_DATABASE_URL=bootstrap.database_url(master['username'], master['password'], os.environ['DB_HOST'], 'silicon_remind'),
    REMIND_TEST_MIGRATOR_DATABASE_URL=runtime['REMIND_TEST_DATABASE_URL'],
    REMIND_MIGRATOR_DATABASE_STATEMENT_TIMEOUT_SECONDS='300')
bootstrap.command(['/usr/local/bin/remind-migrate'], env)
bootstrap.command(['psql','-X','--set','ON_ERROR_STOP=1','--file','/opt/silicon-remind/runtime-grants.sql'], bootstrap.db_env(master,os.environ['DB_HOST'],'silicon_remind'))
print('Release migrations and runtime grants applied; credentials preserved',flush=True)
