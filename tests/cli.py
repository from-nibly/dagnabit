#!/usr/bin/env python3
"""Black-box tests against real SQLite and independent CLI processes."""
import concurrent.futures
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import unittest

BIN = str(Path(os.environ.get('DAGNABIT_BIN', 'target/debug/dagnabit')).resolve())

class CliTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.db = self.root / 'tasks.db'
        self.call('init', '--project', 'test', '--repo', str(self.root))

    def tearDown(self):
        self.tmp.cleanup()

    def call(self, *args, ok=True, stdin=None):
        p = subprocess.run([BIN, '--db', str(self.db), *args], input=stdin,
                           text=True, capture_output=True)
        self.assertEqual(p.returncode == 0, ok, p.stdout + p.stderr)
        return json.loads(p.stdout if p.returncode == 0 else p.stderr)

    def add(self, name, *extra):
        return self.call('task', 'add', '--id', name, '--title', name,
                         '--description', 'scope', '--acceptance', 'verified', *extra)

    def done(self, name):
        return self.call('task', 'done', '--id', name, '--evidence', 'verified evidence')

    def test_diamond(self):
        self.add('a'); self.add('b', '--after', 'a'); self.add('c', '--after', 'a')
        self.add('d', '--after', 'b', '--after', 'c')
        self.assertEqual(self.call('ready')['result']['ready'], ['a'])
        self.assertEqual(self.done('a')['newly_ready'], ['b', 'c'])
        self.assertNotIn('d', self.done('b')['newly_ready'])
        self.assertEqual(self.done('c')['newly_ready'], ['d'])

    def test_external(self):
        self.add('outside', '--execution', 'external', '--source', 'user-only:test')
        self.add('inside', '--after', 'outside')
        s = self.call('ready')['result']
        self.assertEqual(s['ready'], [])
        self.assertEqual(s['external_waiting'][0]['task'], 'inside')
        self.call('task', 'start', '--id', 'outside', ok=False)
        self.call('task', 'observe', '--id', 'outside', '--description', 'still open')
        self.assertEqual(self.call('ready')['result']['ready'], [])
        self.assertEqual(self.done('outside')['newly_ready'], ['inside'])

    def test_markdown_and_holds(self):
        self.add('a')
        self.call('task', 'block', '--id', 'a', '--description-file', '-', stdin='# Decide\nDetails')
        self.assertEqual(self.call('ready')['result']['ready'], [])
        self.call('task', 'done', '--id', 'a', '--evidence', 'x', ok=False)
        self.call('task', 'unblock', '--id', 'a', '--decision', 'approved', '--source', 'human:1')
        self.assertEqual(self.call('ready')['result']['ready'], ['a'])
        f = self.root / 'body.md'; f.write_text('# from file')
        self.call('task', 'update', '--id', 'a', '--description-file', str(f)); f.unlink()
        self.assertEqual(self.call('task', 'show', 'a')['result']['description'], '# from file')
        self.call('task', 'update', '--id', 'a', '--description', 'x', '--description-file', '-', ok=False)

    def test_cycles_missing_and_removal(self):
        self.add('a'); self.add('b', '--after', 'a')
        self.call('dep', 'add', 'a', 'b', '--reason', 'cycle', ok=False)
        self.call('task', 'add', '--id', 'bad', '--title', 'bad', '--description', 'x', '--acceptance', 'x', '--after', 'missing', ok=False)
        self.call('task', 'remove', '--id', 'a', '--reason', 'cancel', ok=False)
        self.call('dep', 'remove', 'b', 'a', '--reason', 'no longer needed')
        self.call('task', 'remove', '--id', 'a', '--reason', 'cancel')

    def test_revisions_and_idempotency(self):
        self.add('a')
        args = ['--request-id', 'start-a', 'task', 'start', '--id', 'a', '--worker', 'session-1']
        first = self.call(*args)
        self.assertEqual(first, self.call(*args))
        self.call('task', 'start', '--id', 'a', ok=False)
        self.call('--request-id', 'start-a', 'task', 'done', '--id', 'a', '--evidence', 'x', ok=False)
        self.call('--expect-revision', '0', 'task', 'update', '--id', 'a', '--title', 'new', ok=False)

    def test_invariants(self):
        self.add('a'); self.add('b', '--after', 'a')
        self.call('task', 'done', '--id', 'b', '--evidence', 'too soon', ok=False)
        self.done('a'); self.call('task', 'start', '--id', 'b')
        self.call('task', 'reopen', '--id', 'a', '--reason', 'changed', ok=False)
        self.add('c')
        self.call('dep', 'add', 'b', 'c', '--reason', 'late', ok=False)

    def test_concurrent_additions_and_busy(self):
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            list(pool.map(lambda i: self.add(f't{i}'), range(24)))
        self.assertEqual(len(self.call('graph')['result']), 24)
        with sqlite3.connect(self.db) as connection:
            connection.execute('BEGIN IMMEDIATE')
            self.call('--busy-timeout-ms', '1', 'task', 'start', '--id', 't0', ok=False)
        self.call('task', 'start', '--id', 't0')

    def test_invalid_inputs_leave_no_mutation(self):
        self.add('a')
        revision = self.call('status')['revision']
        self.call('task', 'done', '--id', 'a', '--description', 'wrong flag', ok=False)
        self.call('task', 'block', '--id', 'a', '--description', '   ', ok=False)
        self.call('task', 'update', '--id', 'a', '--description-file', '-', '--acceptance-file', '-', ok=False)
        self.assertEqual(self.call('status')['revision'], revision)
        self.call('task', 'block', '--id', 'a', '--description', 'Need choice')
        self.call('task', 'unblock', '--id', 'a', '--decision', 'Choose A', '--source', 'human:1')
        history = json.dumps(self.call('history'))
        self.assertIn('Need choice', history)
        self.assertIn('Choose A', history)

    def test_cleanup_guidance_on_closeout(self):
        self.assertEqual(self.add('a')['cleanup_guidance'], [])
        self.add('b')
        self.call('task', 'start', '--id', 'a', '--worker', 'shared-session')
        self.call('task', 'start', '--id', 'b', '--worker', 'shared-session')
        marker = self.root / 'unmerged-work.txt'
        marker.write_text('preserve this work')
        args = ['--request-id', 'close-a', 'task', 'done', '--id', 'a', '--evidence', 'verified']
        receipt = self.call(*args)
        guidance = receipt['cleanup_guidance']
        self.assertEqual(len(guidance), 1)
        self.assertEqual(guidance[0]['task'], 'a')
        self.assertEqual(guidance[0]['worker'], 'shared-session')
        for phrase in ('other tasks', 'Verify ownership', 'acknowledgment',
                       'unmerged work', 'no cleanup authority', 'stops or deletes nothing'):
            self.assertIn(phrase, guidance[0]['instruction'])
        self.assertEqual(self.call(*args), receipt)
        self.assertEqual(self.call('task', 'show', 'b')['result']['state'], 'running')
        self.assertEqual(marker.read_text(), 'preserve this work')
        self.assertEqual(self.call('task', 'update', '--id', 'a', '--title', 'new title')['cleanup_guidance'], [])
        self.add('outside', '--execution', 'external', '--source', 'user-only:test')
        self.assertEqual(self.done('outside')['cleanup_guidance'], [])
        self.add('unused')
        removed = self.call('task', 'remove', '--id', 'unused', '--reason', 'out of scope')
        self.assertEqual(removed['cleanup_guidance'][0]['task'], 'unused')
        self.assertIsNone(removed['cleanup_guidance'][0]['worker'])

    def test_batch_cleanup_and_embedded_guide(self):
        self.add('a'); self.add('b')
        batch = self.root / 'closeout.json'
        batch.write_text(json.dumps([
            ['task', 'done', '--id', 'a', '--evidence', 'verified'],
            ['task', 'remove', '--id', 'b', '--reason', 'not needed'],
        ]))
        receipt = self.call('batch', '--file', str(batch))
        self.assertEqual([g['task'] for g in receipt['cleanup_guidance']], ['a', 'b'])
        guide = self.call('guide', 'conductor')['guide']
        for phrase in ('Closeout: workers and worktrees', 'untracked/ignored files',
                       'One worker/worktree may serve several tasks',
                       'checkpoint and obtain acknowledgment', 'record', 'retained'):
            self.assertIn(phrase.lower(), guide.lower())

    def test_mermaid_snapshot_and_escaping(self):
        self.add('end')
        self.add('b', '--after', 'end')
        self.call('task', 'update', '--id', 'end', '--title', 'Bad"] --> injected["X\u0060 <script> %%{init}%%\nnext')
        revision = self.call('status')['revision']
        graph = self.call('graph', '--format', 'mermaid', '--json')
        diagram = graph['result']
        self.assertTrue(diagram.startswith('flowchart TD\n'))
        self.assertIn('n1 --> n0', diagram)
        self.assertNotIn('injected["', diagram)
        self.assertNotIn('<script>', diagram)
        self.assertNotIn('%%{', diagram)
        self.assertIn('#34;', diagram)
        self.assertIn('#96;', diagram)
        self.assertEqual(graph, self.call('graph', '--format', 'mermaid', '--json'))
        raw = subprocess.check_output([BIN, '--db', str(self.db), 'graph', '--format', 'mermaid'], text=True)
        self.assertEqual(raw, diagram)
        self.assertEqual(self.call('status')['revision'], revision)
        self.assertEqual(self.call('graph')['result'], self.call('graph', '--format', 'json')['result'])
        self.call('graph', '--format', 'invalid', ok=False)

    def test_mermaid_states_and_empty(self):
        self.assertIn('No tasks', self.call('graph', '--format', 'mermaid', '--json')['result'])
        for name in ('ready', 'running', 'done', 'removed', 'held'):
            self.add(name)
        self.add('waiting', '--after', 'running')
        self.add('external', '--execution', 'external', '--source', 'user-only:test')
        self.call('task', 'start', '--id', 'running')
        self.done('done')
        self.call('task', 'remove', '--id', 'removed', '--reason', 'cancel')
        self.call('task', 'block', '--id', 'held', '--description', 'Need decision')
        diagram = self.call('graph', '--format', 'mermaid', '--json')['result']
        for state in ('<br/>Ready', '<br/>Running', '<br/>Done', '<br/>Awaiting human decision', '<br/>Waiting', '<br/>Pending / External'):
            self.assertIn(state, diagram)
        self.assertNotIn('<br/>Removed', diagram)
        included = self.call('graph', '--format', 'mermaid', '--include-removed', '--json')['result']
        self.assertIn('<br/>Removed', included)
        self.assertIn('removed', self.call('graph')['result'])
        self.call('graph', '--include-removed', ok=False)

    def test_mermaid_colors_and_wrapping(self):
        for name in ('a-done', 'b-running', 'c-pending', 'd-external', 'e-held', 'f-ext-done'):
            extra = ['--execution', 'external', '--source', 'user-only:test'] if 'ext' in name else []
            self.add(name, *extra)
        self.done('a-done'); self.done('f-ext-done')
        self.call('task', 'start', '--id', 'b-running')
        self.call('task', 'block', '--id', 'e-held', '--description', 'Decision')
        title = 'A very long title with quotes " and <script> plus ' + 'X' * 80
        self.call('task', 'update', '--id', 'c-pending', '--title', title)
        diagram = self.call('graph', '--format', 'mermaid', '--json')['result']
        for assignment in ('class n0 done', 'class n1 running', 'class n2 conductor',
                           'class n3 external', 'class n4 conductor', 'class n5 done',
                           'style n4 stroke:#b91c1c,stroke-width:3px'):
            self.assertIn(assignment, diagram)
        for color in ('#dcfce7', '#fef9c3', '#ffffff', '#dbeafe', 'color:#111827'):
            self.assertIn(color, diagram)
        self.assertNotIn('<script>', diagram)
        self.assertNotIn('X' * 37, diagram)
        self.assertIn('#34;', diagram)

    def test_mermaid_removed_edges_and_empty(self):
        self.add('a'); self.add('b', '--after', 'a')
        self.call('task', 'remove', '--id', 'b', '--reason', 'cancel')
        diagram = self.call('graph', '--format', 'mermaid', '--json')['result']
        self.assertNotIn('-->', diagram)
        included = self.call('graph', '--format', 'mermaid', '--include-removed', '--json')['result']
        self.assertIn('n0 --> n1', included)
        self.call('task', 'remove', '--id', 'a', '--reason', 'cancel')
        self.assertIn('No tasks', self.call('graph', '--format', 'mermaid', '--json')['result'])

    def test_mermaid_outstanding_and_immediate_prerequisites(self):
        self.add('a-ancestor')
        self.add('b-context', '--after', 'a-ancestor')
        self.add('c-running', '--after', 'b-context')
        self.add('d-pending', '--after', 'c-running')
        self.add('e-unrelated')
        self.add('f-removed')
        self.add('g-external', '--execution', 'external', '--source', 'user-only:test')
        self.add('h-held')
        for name in ('a-ancestor', 'b-context', 'e-unrelated'):
            self.done(name)
        self.call('task', 'start', '--id', 'c-running')
        self.call('task', 'remove', '--id', 'f-removed', '--reason', 'cancel')
        self.call('task', 'block', '--id', 'h-held', '--description', 'Need human')
        revision = self.call('status')['revision']
        diagram = self.call('graph', '--format', 'mermaid', '--outstanding-only', '--json')['result']
        for name in ('b-context', 'c-running', 'd-pending', 'g-external', 'h-held'):
            self.assertIn(name + '<br/>', diagram)
        for name in ('a-ancestor', 'e-unrelated', 'f-removed'):
            self.assertNotIn(name + '<br/>', diagram)
        self.assertIn('class n0 done', diagram)
        self.assertIn('n0 --> n1', diagram)
        self.assertIn('n1 --> n2', diagram)
        self.assertEqual(self.call('status')['revision'], revision)
        self.assertIn('a-ancestor<br/>', self.call('graph', '--format', 'mermaid', '--json')['result'])
        self.call('graph', '--outstanding-only', ok=False)
        self.call('graph', '--format', 'mermaid', '--outstanding-only', '--include-removed', ok=False)

    def test_mermaid_no_outstanding_tasks(self):
        self.add('finished'); self.done('finished')
        diagram = self.call('graph', '--format', 'mermaid', '--outstanding-only', '--json')['result']
        self.assertIn('No outstanding tasks', diagram)
        self.assertNotIn('finished', diagram)

    def test_mermaid_exclude_prunes_only_unshared_prerequisites(self):
        self.add('a-shared')
        self.add('b-old')
        self.add('c-private', '--after', 'b-old')
        self.add('d-excluded', '--after', 'a-shared', '--after', 'c-private')
        self.add('e-retained', '--after', 'a-shared')
        self.add('f-independent')
        before = self.call('graph')
        diagram = self.call('graph', '--format', 'mermaid', '--exclude', 'd-excluded', '--json')['result']
        for name in ('a-shared', 'e-retained', 'f-independent'):
            self.assertIn(name + '<br/>', diagram)
        for name in ('b-old', 'c-private', 'd-excluded'):
            self.assertNotIn(name + '<br/>', diagram)
        self.assertIn('n0 --> n1', diagram)
        self.assertEqual(before, self.call('graph'))
        both = self.call('graph', '--format', 'mermaid', '--exclude', 'd-excluded', '--exclude', 'e-retained', '--json')['result']
        self.assertNotIn('a-shared<br/>', both)
        self.assertIn('f-independent<br/>', both)
        repeated = self.call('graph', '--format', 'mermaid', '--exclude', 'd-excluded', '--exclude', 'd-excluded', '--json')['result']
        self.assertEqual(diagram, repeated)

    def test_mermaid_exclude_internal_and_outstanding(self):
        self.add('a'); self.add('b', '--after', 'a'); self.add('c', '--after', 'b')
        self.done('a'); self.done('b')
        diagram = self.call('graph', '--format', 'mermaid', '--outstanding-only', '--exclude', 'b', '--json')['result']
        self.assertNotIn('b<br/>', diagram)
        self.assertNotIn('a<br/>', diagram)
        self.assertIn('c<br/>', diagram)
        self.assertIn('<br/>Ready', diagram)
        self.assertNotIn('-->', diagram)
        self.call('task', 'reopen', '--id', 'b', '--reason', 'needs more work')
        waiting = self.call('graph', '--format', 'mermaid', '--outstanding-only', '--exclude', 'b', '--json')['result']
        self.assertIn('<br/>Waiting', waiting)
        self.assertNotIn('b<br/>', waiting)
        empty = self.call('graph', '--format', 'mermaid', '--outstanding-only', '--exclude', 'c', '--json')['result']
        self.assertIn('No tasks in this view', empty)
        self.call('graph', '--format', 'mermaid', '--exclude', 'missing', ok=False)
        self.call('graph', '--exclude', 'c', ok=False)
        self.assertEqual(self.call('task', 'show', 'c')['result']['state'], 'pending')

    def test_batch_and_backup(self):
        self.add('a'); self.add('b', '--after', 'a'); self.add('c')
        batch = self.root / 'batch.json'
        batch.write_text(json.dumps([['dep','remove','b','a','--reason','rewire'], ['dep','add','b','c','--reason','rewire']]))
        self.call('batch', '--file', str(batch))
        self.assertEqual(self.call('task', 'show', 'b')['result']['after'], ['c'])
        batch.write_text(json.dumps([['dep','remove','b','c','--reason','rewire'], ['dep','add','b','missing','--reason','rewire']]))
        self.call('batch', '--file', str(batch), ok=False)
        self.assertEqual(self.call('task', 'show', 'b')['result']['after'], ['c'])
        destination = self.root / 'backup.db'
        self.call('backup', str(destination))
        with sqlite3.connect(destination) as db:
            self.assertEqual(db.execute('pragma integrity_check').fetchone()[0], 'ok')

if __name__ == '__main__':
    unittest.main()
