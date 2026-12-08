#!/usr/bin/env python3
"""Regression checks for publication gates; no release is created."""
import copy
import json
import pathlib
import unittest

from release_gate import GATES, validate

SHA = 'a' * 40


class ReleaseGateTests(unittest.TestCase):
    def setUp(self):
        self.record = {'schema_version': 1, 'version': '0.2.0', 'source_commit': SHA,
                       'gates': {name: {'passed': True, 'evidence': ['docs/validation/result.json']}
                                 for name in GATES}}

    def test_accepts_complete_matching_evidence(self):
        validate(self.record, '0.2.0', SHA)

    def test_current_repository_cannot_publish(self):
        path = pathlib.Path(__file__).resolve().parents[1] / 'packaging/validation.json'
        with self.assertRaises(ValueError):
            validate(json.loads(path.read_text()), '0.2.0', SHA)

    def test_rejects_stale_identity_and_prereleases(self):
        for version, commit in [('0.2.1', SHA), ('0.2.0', 'b' * 40), ('0.2.0-rc.1', SHA),
                                ('0.2.0', 'a' * 7), ('00.2.0', SHA)]:
            with self.subTest(version=version, commit=commit), self.assertRaises(ValueError):
                validate(self.record, version, commit)

    def test_short_validation_is_limited_to_the_approved_070_commit(self):
        sha = '025084159f2cd17ee7b75c8e2b41120669e6a3ed'
        record = self.record
        record.update(version='0.7.0', source_commit=sha)
        gate = record['gates']['dashboard_hour']
        gate.update(passed=False, status='skipped_by_maintainer')
        record['gates']['fuzzing'].update(gate)
        validate(record, '0.7.0', sha)
        for version, commit in [('0.7.1', sha), ('0.7.0', SHA)]:
            with self.assertRaises(ValueError):
                validate(dict(record, version=version, source_commit=commit), version, commit)
        for name, change in [('dashboard_hour', {'status': 'failed'}),
                             ('dashboard_hour', {'evidence': []}),
                             ('fuzzing', {'status': 'failed'}), ('fuzzing', {'evidence': []}),
                             ('default_memory', gate), ('performance', gate)]:
            other = copy.deepcopy(record)
            other['gates'][name].update(change)
            with self.assertRaises(ValueError):
                validate(other, '0.7.0', sha)

    def test_day_soaks_never_block_or_require_a_waiver(self):
        validate(self.record, '0.2.0', SHA)
        for status in ({'passed': False, 'evidence': []}, {'status': 'running'},
                       {'status': 'failed'}, {'passed': True, 'evidence': ['result']}):
            with self.subTest(status=status):
                self.record['gates']['linux_day'] = status
                validate(self.record, '0.2.0', SHA)
        self.record['gates']['performance']['passed'] = False
        with self.assertRaises(ValueError):
            validate(self.record, '0.2.0', SHA)

    def test_rejects_missing_gate_or_unsubstantiated_pass(self):
        for missing in GATES:
            record = copy.deepcopy(self.record)
            del record['gates'][missing]
            with self.assertRaises(ValueError):
                validate(record, '0.2.0', SHA)
        for passed, evidence in [(False, ['result']), ('true', ['result']), (True, []),
                                 (True, ['']), (True, 'result')]:
            record = copy.deepcopy(self.record)
            record['gates']['performance'] = {'passed': passed, 'evidence': evidence}
            with self.assertRaises(ValueError):
                validate(record, '0.2.0', SHA)


if __name__ == '__main__':
    unittest.main()
