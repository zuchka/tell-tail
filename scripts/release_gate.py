#!/usr/bin/env python3
"""Require recorded validation for the exact stable version and source commit."""
import argparse
import json
import re

GATES = frozenset(('correctness', 'fuzzing', 'dashboard_hour',
                   'default_memory', 'maximum_memory', 'responsiveness',
                   'performance', 'compatibility', 'distribution'))
VERSION = r'(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)'


# The maintainer skipped the one-hour dashboard and extended fuzz runs for this source.
# Keep the result unpassed and require the same evidence checks as other gates.
SHORT_VALIDATION_SOURCE = ('0.7.0', '025084159f2cd17ee7b75c8e2b41120669e6a3ed')


def validate(record, version, commit):
    if not re.fullmatch(VERSION, version):
        raise ValueError('a stable x.y.z version is required')
    if not re.fullmatch(r'[0-9a-f]{40}', commit):
        raise ValueError('a full source commit SHA is required')
    if record.get('schema_version') != 1:
        raise ValueError('unsupported validation schema')
    if record.get('version') != version or record.get('source_commit') != commit:
        raise ValueError('validation does not cover this version and source commit')
    gates = record.get('gates', {})
    # Accept historical day-soak records, but they are optional background data.
    if not GATES <= set(gates) or set(gates) - GATES - {'linux_day'}:
        raise ValueError('validation must cover every required release gate')
    for name in GATES:
        gate = gates[name]
        evidence = gate.get('evidence')
        skipped = (name in ('dashboard_hour', 'fuzzing')
                   and (version, commit) == SHORT_VALIDATION_SOURCE
                   and gate.get('passed') is False and gate.get('status') == 'skipped_by_maintainer')
        if ((gate.get('passed') is not True and not skipped) or not isinstance(evidence, list)
                or not evidence or not all(isinstance(item, str) and item.strip() for item in evidence)):
            raise ValueError(f'release gate has not passed with evidence: {name}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--validation', required=True)
    parser.add_argument('--version', required=True)
    parser.add_argument('--commit', required=True)
    args = parser.parse_args()
    try:
        with open(args.validation) as source:
            record = json.load(source)
            validate(record, args.version, args.commit)
    except (ValueError, OSError, TypeError, AttributeError) as error:
        parser.exit(1, f'Release blocked: {error}\n')
    for name in ('dashboard_hour', 'fuzzing'):
        if not record['gates'][name]['passed']:
            print(f'{name} skipped by the maintainer for this candidate.')
    print(f'Validation covers {args.version} at {args.commit}')



if __name__ == '__main__':
    main()
