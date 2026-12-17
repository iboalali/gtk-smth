#!/usr/bin/env python3
# long-list driven only through the agent (gtk-smth-agent): filter the rows, open one,
# go back with Escape, clear the filter. Every step by id or query; each action waits
# until the window has settled and answers with what changed.
#
#   demos/scripts/agent-long-list.py target/debug/long-list
#
# A debug build (the agent is off in release builds). Exit status 1 if a check failed.
import os, sys
sys.dont_write_bytecode = True  # (no __pycache__ next to the scripts)
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from smth_agent import launch

with launch([sys.argv[1]], options='quiet') as app:
    app.wait()
    r = app.type('search-box', 'garden')
    rows = app.lines('list-item')
    app.check(f'the filter leaves rows with "garden" ({len(rows)} shown)',
              rows and all('garden' in l for l in rows))
    first = app.find('list-item')[0]
    name = app.node(first)['name']
    r = app.click(f'[{first}] > button "Open"')
    app.check('Open: a page with a Back button', app.find('button "Back"') and '+' in r['diff'])
    number = name.split(':')[0].removeprefix('Row ')
    app.check(f'the page shows #{number}', app.find(f'label "#{number}"'))
    r = app.key('Escape')                                    # the navigation view's shortcut
    app.check('Escape: back on the list', not app.find('button "Back"') and app.find('list-item'))
    app.check('the focus back on the Open button it was clicked on', 'focused' in app.lines(f'[{first}] > button "Open"')[0])
    r = app.type('search-box', '', replace=True)
    app.check('the filter cleared: every row', 'rows=5000' in app.lines('list')[0])
