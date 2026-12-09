"""Run with python3 -m unittest discover -s site/scripts."""
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import build_tell_tail_docs as site


class PrunedGuides(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.checkout = Path(temp.name) / 'source'
        self.guides = self.checkout / 'docs/guides'
        self.out = Path(temp.name) / 'staged'
        self.out.mkdir()

    def test_stages_guides_and_rewrites_outside_repo_links(self):
        self.guides.mkdir(parents=True)
        (self.guides / 'navigation.yml').write_text('- Start here: index.md\n- Install: install.md\n')
        (self.guides / 'index.md').write_text('# Tell-Tail {{version}} ({{ref}})\n[Install](install.md)\n[Design](../DESIGN.md)\n')
        (self.guides / 'install.md').write_text('# Install {{version}}\n')
        nav, tasks = site.stage_guides(self.checkout, self.out, 'abc123', version='0.8.0')
        self.assertEqual(nav, [{'Start here': 'index.md'}, {'Install': 'install.md'}])
        self.assertEqual(tasks, ['index.md', 'install.md'])
        rendered = (self.out / 'index.md').read_text()
        self.assertIn('# Tell-Tail 0.8.0 (abc123)', rendered)
        self.assertIn('[Install](install.md)', rendered)
        self.assertIn(f"[Design]({site.PRODUCT['repositoryUrl']}/blob/abc123/docs/DESIGN.md)", rendered)

    def test_incomplete_bundle_fails_loudly(self):
        self.guides.mkdir(parents=True)
        with self.assertRaisesRegex(FileNotFoundError, 'navigation.yml'):
            site.stage_guides(self.checkout, self.out, 'abc123')
        (self.guides / 'navigation.yml').write_text('- Start here: index.md\n')
        with self.assertRaisesRegex(FileNotFoundError, 'index.md'):
            site.stage_guides(self.checkout, self.out, 'abc123')

    def test_resolve_ref_rejects_unpinned_branch_names(self):
        self.assertEqual(len(site.resolve_ref('HEAD')), 40)
        sha = 'a' * 40
        self.assertEqual(site.resolve_ref(sha), sha)
        with self.assertRaises(ValueError):
            site.resolve_ref('main')
