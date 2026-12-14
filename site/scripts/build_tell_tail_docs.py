"""Publish Tell-Tail's pruned 0.8.0 guides from docs/guides/ at pinned revisions or HEAD."""
import json
from pathlib import Path
import posixpath
import re
import shutil
import subprocess
from tempfile import TemporaryDirectory
import sys
from urllib.parse import urlsplit
import yaml

ROOT = Path(__file__).resolve().parents[1]
REPO = ROOT.parent
PRODUCT = json.loads((ROOT / 'release.json').read_text())


def resolve_ref(ref):
    """Allow an immutable 40-char SHA or HEAD (for local working-tree builds)."""
    if ref == 'HEAD':
        return subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=REPO, text=True).strip()
    if re.fullmatch(r'[0-9a-f]{40}', ref):
        return ref
    raise ValueError(f'Tell-Tail docs ref must be a 40-char commit SHA or HEAD, got: {ref!r}')


def rewrite_links(markdown, source_path, guide_names, resolved_ref):
    """Keep published guide links local; point outside repo files to the pinned blob URL."""
    def link(match):
        target = match[1]
        parsed = urlsplit(target)
        if parsed.scheme or parsed.netloc or not parsed.path or target.startswith('/'):
            return match[0]
        path = posixpath.normpath(posixpath.join(posixpath.dirname(source_path), parsed.path))
        fragment = '#' + parsed.fragment if parsed.fragment else ''
        if path.startswith('docs/guides/'):
            rel = path.removeprefix('docs/guides/')
            if rel in guide_names or rel.startswith('screens/'):
                return '](' + rel + fragment + ')'
        return '](' + PRODUCT['repositoryUrl'] + '/blob/' + resolved_ref + '/' + path + fragment + ')'

    return re.sub(r'\]\(([^\s)]+)\)', link, markdown)


def stage_guides(checkout, docs, resolved_ref, version=None):
    """Stage docs/guides/*.md and navigation.yml into the MkDocs build directory."""
    guides = checkout / 'docs/guides'
    if not (guides / 'navigation.yml').is_file():
        raise FileNotFoundError(guides / 'navigation.yml')
    if not (guides / 'index.md').is_file():
        raise FileNotFoundError(guides / 'index.md')
    nav = yaml.safe_load((guides / 'navigation.yml').read_text())
    ver = version or PRODUCT['version']
    md_files = sorted(guides.glob('*.md'))
    guide_names = {f.name for f in md_files}
    tasks = []
    for guide in md_files:
        text = (guide.read_text()
                .replace('{{version}}', ver)
                .replace('{{ref}}', resolved_ref))
        text = rewrite_links(text, f'docs/guides/{guide.name}', guide_names, resolved_ref)
        (docs / guide.name).write_text(text)
        tasks.append(guide.name)
    screens = guides / 'screens'
    if screens.is_dir():
        shutil.copytree(screens, docs / 'screens')
    return nav, tasks


def extract_checkout(ref, workspace):
    """Return a directory containing docs/guides for ref (working tree if HEAD, else git archive)."""
    if ref == 'HEAD':
        return REPO
    checkout = workspace / ref
    if not checkout.exists():
        checkout.mkdir()
        archive = subprocess.check_output(['git', 'archive', ref, 'docs/guides'], cwd=REPO)
        subprocess.run(['tar', '-xf', '-', '-C', checkout], input=archive, check=True)
    return checkout


def build_tell_tail(output, workspace, preview_host=False):
    for preview, raw_ref in ((False, PRODUCT['docsRef']), (True, PRODUCT['previewRef'])):
        resolved_ref = resolve_ref(raw_ref)
        checkout = extract_checkout(raw_ref, workspace)
        stage = workspace / ('tell-tail-preview' if preview else 'tell-tail-stable')
        docs = stage / 'docs'
        docs.mkdir(parents=True)
        nav, tasks = stage_guides(checkout, docs, resolved_ref)
        if preview_host:
            for page in docs.glob('*.md'):
                page.write_text(page.read_text().replace(
                    PRODUCT['websiteUrl'] + '/install.sh',
                    PRODUCT['previewWebsiteUrl'] + '/install.sh',
                ))
        shutil.copytree(
            ROOT / 'assets/tell-tail',
            docs / 'assets/tell-tail',
            ignore=shutil.ignore_patterns('launch-film.*', 'launch-poster.*'),
        )
        (docs / 'stylesheets').mkdir()
        shutil.copy2(ROOT / 'assets/tokens.css', docs / 'stylesheets/tokens.css')
        shutil.copy2(ROOT / 'docs/stylesheets/extra.css', docs / 'stylesheets/extra.css')
        shutil.copy2(ROOT / 'docs/guides.css', docs / 'stylesheets/guides.css')
        shutil.copy2(ROOT / 'docs/tables.js', docs / 'tables.js')

        config = yaml.safe_load((ROOT / 'mkdocs.yml').read_text())
        path = 'docs/next/' if preview else 'docs/'
        destination = output / path
        config.update(
            site_name='Tell-Tail',
            site_description='Tell-Tail is tail -f and a local SQLite flight recorder for coding agents, MCP servers, and local app logs.',
            site_url=PRODUCT['websiteUrl'] + '/' + path,
            copyright='Tell-Tail · MIT · Created and maintained by <a href="https://github.com/zuchka">Matt Abrams</a>',
            docs_dir=str(docs),
            site_dir=str(destination),
            hooks=[str(ROOT / 'scripts/tell_tail_docs_hooks.py')],
            nav=nav,
            extra={
                'repository_url': PRODUCT['repositoryUrl'],
                'tell_tail_preview': preview,
                'tell_tail_ref': resolved_ref,
                'tell_tail_version': PRODUCT['version'],
                'task_guides': tasks,
            },
        )
        config['extra_css'].append('stylesheets/guides.css')
        config['extra_javascript'] = ['tables.js']
        config['markdown_extensions'].append('md_in_html')
        config['theme']['logo'] = config['theme']['favicon'] = 'assets/tell-tail/logo.svg'
        config['theme']['custom_dir'] = str(ROOT / 'docs/overrides')
        config_file = stage / 'mkdocs.yml'
        config_file.write_text(yaml.safe_dump(config, sort_keys=False))
        subprocess.run([sys.executable, '-m', 'mkdocs', 'build', '--strict', '-f', str(config_file)], check=True)
        (destination / 'build-info.json').write_text(json.dumps({
            'product': 'tell-tail',
            'source': resolved_ref,
            'version': PRODUCT['version'],
            'channel': 'preview' if preview else 'stable',
        }, indent=2) + '\n')
        if preview:
            (destination / 'sitemap.xml').unlink(missing_ok=True)
            (destination / 'sitemap.xml.gz').unlink(missing_ok=True)


if __name__ == '__main__':
    with TemporaryDirectory() as tmp:
        output = Path(tmp) / 'output'
        build_tell_tail(output, Path(tmp), '--preview' in sys.argv)
        dest = ROOT / 'dist/docs'
        if dest.exists():
            shutil.rmtree(dest)
        shutil.copytree(output / 'docs', dest)
