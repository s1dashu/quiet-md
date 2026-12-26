"""What `feel.py` plays. Points are the window's, 1280 × 800, with the interface in Chinese."""
from pathlib import Path
here = Path(__file__).resolve().parent
OPEN = 'click 873 764\nwait 400\n'
CONTENT = OPEN + 'click 523 76\nwait 900\n'
PIC, GREEN = 'click 600 330\nwait 700\n', 'mods shift\nclick 700 220\nmods\nwait 700\n'  # one click on words types in them
BOTH = 'mods shift\nclick 700 220\nmods\nwait 900\n'
def pull(x, y, to, ms=450): return f'down {x} {y}\npull {to[0]} {to[1]} {ms}\nup {to[0]} {to[1]}\n'
def tool(x): return OPEN + f'click {x} 76\nwait 300\n'
def menu(x, y): return f'click {x} {y}\nwait 300\n'
def pic(do, **k): return dict(watch=['pic', 'blue'], before=CONTENT + PIC, do=do, **k)
def words(do, **k): return dict(watch=['green', 'blue'], before=CONTENT + GREEN, do=do, **k)

FORM, BLACK = OPEN + 'click 962 76\nwait 400\nclick 1010 418\nwait 700\n', OPEN + 'click 962 76\nwait 400\nclick 1000 386\nwait 700\n'
FIELD = FORM + 'click 543 76\nwait 200\n' + pull(600, 560, (800, 590)) + 'wait 900\n'
PAGES = OPEN + 'click 306 70\nwait 900\nclick 434 70\nwait 1200\n'

SCENES = {
    # pictures
    'picture-insert-drag': dict(watch=['new', 'blue'], drag='new', before=CONTENT + f'pick {here}/v.png\nclick 775 76\nwait 700\n',
        do='click 800 600\nwait 900\n' + pull(800, 600, (900, 560), 500) + 'wait 1200\n'),
    'picture-insert-drag-at-once': dict(watch=['new', 'blue'], drag='new', before=CONTENT + f'pick {here}/v.png\nclick 775 76\nwait 700\n',
        do='click 800 600\n' + pull(800, 600, (900, 560), 500) + 'wait 1200\n'),
    'picture-drag': pic(pull(600, 330, (820, 600)) + 'wait 900\n', drag='pic'),
    'picture-drag-unpicked': dict(watch=['pic', 'blue'], drag='pic', before=CONTENT, do='move 600 330\nwait 60\n' + pull(600, 330, (820, 600)) + 'wait 900\n'),
    'picture-drag-over-words': pic(pull(600, 330, (640, 440)) + 'wait 900\n'),
    'picture-drag-twice': pic(pull(600, 330, (820, 600), 300) + pull(820, 600, (720, 560), 300) + 'wait 900\n', drag='pic'),
    'picture-size': pic(pull(663, 417, (820, 520)) + 'wait 900\n'),
    'picture-side': pic(pull(663, 350, (820, 350)) + 'wait 900\n'),
    'picture-nudge': pic('key right\nkey right\nkey right\nkey down\nkey down\nwait 900\n', stray=False),
    'picture-turn': pic('click 559 251\nwait 900\n'),
    'picture-crop': pic('click 490 251\nwait 400\n' + pull(663, 417, (590, 380)) + 'wait 200\nkey enter\nwait 900\n'),
    'picture-replace': dict(watch=['blue'], before=CONTENT + PIC + f'pick {here}/v.png\n', do='click 439 251\nwait 1200\n'),
    'picture-delete-undo': dict(watch=[], before=CONTENT + PIC, do='key backspace\nwait 700\nkey cmd-z\nwait 900\n'),
    'picture-drag-undo': pic(pull(600, 330, (820, 600)) + 'wait 500\nkey cmd-z\nwait 700\nkey cmd-shift-z\nwait 900\n'),
    # paragraphs
    'words-drag': words(pull(700, 220, (720, 600)) + 'wait 900\n', drag='green'),
    'words-drag-twice': words(pull(700, 220, (720, 600), 300) + pull(720, 600, (700, 560), 300) + 'wait 900\n', drag='green'),
    'words-narrower': words(pull(1093, 223, (820, 223), 700) + 'wait 900\n'),
    'words-colour': dict(watch=['blue'], before=CONTENT + GREEN, do='click 830 158\nwait 900\n'),
    'words-bold': words('click 648 158\nwait 900\n'),
    'words-type': dict(watch=['green', 'blue'], before=CONTENT, do='click 700 220\nwait 500\ntype Quite \nwait 400\nclick 950 600\nwait 900\n', late=False),
    'words-open-close': dict(watch=['green', 'blue'], before=CONTENT, do='click 700 220\nwait 600\nkey escape\nwait 900\n', late=False),
    'words-delete-undo': dict(watch=[], before=CONTENT + GREEN, do='key backspace\nwait 700\nkey cmd-z\nwait 900\n'),
    'words-add': dict(watch=['blue'], before=CONTENT + 'click 694 76\nwait 200\n', do='click 600 600\nwait 300\ntype New words here\nwait 300\nclick 950 680\nwait 900\n', late=False),
    'words-drag-unpicked': dict(watch=['green', 'blue'], drag='green', before=CONTENT, do='move 700 220\nwait 60\n' + pull(700, 220, (720, 600)) + 'wait 900\n'),
    # several at once, copied, and by the right button
    'several-drag': pic(BOTH + pull(600, 330, (700, 520)) + 'wait 1200\n', stray=False),
    'several-nudge': pic(BOTH + 'key right\nkey right\nkey down\nwait 1200\n', stray=False),
    'several-delete-undo': dict(watch=[], before=CONTENT + PIC, do=BOTH + 'key backspace\nwait 700\nkey cmd-z\nwait 900\n', stray=False),
    'several-band': dict(watch=['blue'], before=CONTENT, do=pull(425, 200, (900, 440), 600) + 'wait 900\n', stray=False),
    'content-all': dict(watch=['blue'], before=CONTENT, do='key cmd-a\nwait 900\n'),
    'picture-copy-paste': pic('key cmd-c\nwait 500\nkey cmd-v\nwait 1200\n', stray=False),
    'picture-twice-drag': pic('key cmd-d\nwait 900\n' + pull(618, 348, (800, 600)) + 'wait 900\n', stray=False),
    'picture-cut-paste': dict(watch=[], before=CONTENT + PIC, do='key cmd-x\nwait 700\nkey cmd-v\nwait 1200\n', stray=False),
    'words-copy-paste': words('key cmd-c\nwait 500\nkey cmd-v\nwait 1200\n', stray=False),
    'screenshot-paste': dict(watch=['new', 'blue'], drag='new', before=CONTENT + f'clip image {here}/v.png\n', do='move 700 600\nwait 200\nkey cmd-v\nwait 1200\n' + pull(700, 450, (800, 560)) + 'wait 900\n', stray=False),
    'mark-screenshot-paste': dict(watch=['new'], before=OPEN + f'clip image {here}/v.png\n', do='move 700 600\nwait 200\nkey cmd-v\nwait 1200\n'),
    'picture-menu': dict(watch=['blue'], before=CONTENT, do='rclick 600 330\nwait 900\n'),
    'words-menu': dict(watch=['blue'], before=CONTENT, do='rclick 700 220\nwait 900\n'),
    'mark-menu': dict(watch=['red'], before=tool(742) + menu(780, 112) + pull(700, 560, (900, 680)) + 'wait 900\nkey escape\nwait 300\n', do='rclick 701 600\nwait 900\n', stray=False),
    'mark-copy-paste': dict(watch=['red'], before=tool(742) + menu(780, 112) + pull(700, 560, (900, 680)) + 'wait 900\n', do='key cmd-c\nwait 400\nkey cmd-v\nwait 900\n'),
    'mark-several-drag': dict(watch=['red'], before=tool(742) + menu(780, 112) + pull(700, 560, (900, 680)) + 'wait 900\nkey cmd-d\nwait 900\nkey cmd-a\nwait 500\n', do=pull(701, 600, (600, 560)) + 'wait 900\n'),
    # annotations
    'mark-shape': dict(watch=['red'], before=tool(742) + menu(780, 112), do=pull(700, 560, (900, 680)) + 'wait 900\n'),
    'mark-shape-drag': dict(watch=['red'], drag='red', before=tool(742) + menu(780, 112) + pull(700, 560, (900, 680)) + 'wait 900\n', do=pull(701, 590, (760, 570)) + 'wait 900\n'),
    'mark-shape-size': dict(watch=['red'], before=tool(742) + menu(780, 112) + pull(700, 560, (900, 680)) + 'wait 900\n', do=pull(900, 680, (980, 640)) + 'wait 900\n'),
    'mark-shape-nudge': dict(watch=['blue'], before=tool(742) + menu(780, 112) + pull(700, 560, (900, 680)) + 'wait 900\n', do='key right\nkey right\nkey right\nkey down\nwait 900\n', stray=False),
    'mark-shape-delete-undo': dict(watch=[], before=tool(742) + menu(780, 112) + pull(700, 560, (900, 680)) + 'wait 900\n', do='key backspace\nwait 700\nkey cmd-z\nwait 900\n'),
    'mark-pen': dict(watch=['red'], before=tool(677), do=pull(600, 560, (700, 640), 300) + pull(720, 560, (800, 640), 300) + pull(820, 560, (900, 640), 300) + 'wait 1300\n'),
    'mark-highlight': dict(watch=['yellow'], once=(920, 890, 1810, 940), before=tool(560) + menu(600, 111), do=pull(470, 452, (900, 452)) + 'wait 900\n'),
    'mark-chosen': dict(watch=[], once=(920, 890, 1810, 940), before=OPEN + pull(470, 452, (900, 452)) + 'wait 900\n', do='click 540 420\nwait 1200\n'),
    'mark-chosen-under': dict(watch=[], once=(920, 890, 1810, 940), before=OPEN + pull(470, 452, (900, 452)) + 'wait 900\n', do='click 690 420\nwait 1200\n'),
    'mark-chosen-strike': dict(watch=[], once=(920, 890, 1810, 940), before=OPEN + pull(470, 452, (900, 452)) + 'wait 900\n', do='click 722 420\nwait 1200\n'),
    'mark-chosen-lines': dict(watch=[], once=(920, 890, 2200, 990), before=OPEN + pull(470, 452, (900, 480)) + 'wait 900\n', do='click 620 420\nwait 1200\n'),
    'mark-note': dict(watch=[], before=tool(613), do='click 800 600\nwait 500\ntype A note\nwait 200\nkey cmd-enter\nwait 900\n', late=False),
    'mark-text': dict(watch=[], before=tool(645), do='click 700 600\nwait 400\ntype Some words\nwait 300\nclick 1000 690\nwait 900\n', late=False),
    'mark-stamp': dict(watch=['red'], before=tool(856) + menu(902, 111), do='move 700 600\nwait 200\nclick 700 600\nwait 900\n'),
    'mark-picture-drag': dict(watch=['new'], drag='new', before=OPEN + f'pick {here}/v.png\nclick 910 76\nwait 300\nclick 945 111\nwait 700\n', do='click 700 600\nwait 700\n' + pull(700, 600, (850, 560)) + 'wait 900\n'),
    'mark-erase': dict(watch=[], before=tool(677) + pull(600, 560, (800, 640)) + 'wait 900\nclick 710 76\nwait 300\n', do=pull(690, 560, (710, 640), 300) + 'wait 900\n'),
    'mark-line-end': dict(watch=['red'], before=tool(742) + menu(780, 176) + pull(700, 560, (900, 620)) + 'wait 900\n', do=pull(900, 620, (960, 560)) + 'wait 900\n'),
    'mark-text-again': dict(watch=[], before=tool(645) + 'click 700 600\nwait 400\ntype Some words\nwait 300\nclick 1000 690\nwait 900\n', do='dclick 730 600\nwait 400\ntype more \nwait 300\nclick 1000 690\nwait 900\n', late=False),
    'mark-shape-colour': dict(watch=['blue'], before=tool(742) + menu(780, 112) + pull(700, 560, (900, 680)) + 'wait 900\n', do='click 750 526\nwait 900\n'),
    'mark-tick': dict(watch=[], before=tool(742) + menu(780, 283), do='move 700 600\nwait 200\nclick 700 600\nwait 300\nmove 760 620\nwait 100\nclick 760 620\nwait 900\n', late=False),
    # callouts, notes, files, signatures
    'mark-callout': dict(watch=[], before=tool(742) + menu(780, 241), do=pull(700, 640, (820, 560)) + 'wait 400\ntype Look here\nwait 300\nclick 1040 700\nwait 900\n', late=False),
    'mark-callout-drag': dict(watch=['blue'], before=tool(742) + menu(780, 241) + pull(700, 640, (820, 560)) + 'wait 400\ntype Look here\nwait 300\nclick 1040 700\nwait 900\nclick 850 560\nwait 600\n', do=pull(850, 560, (900, 620)) + 'wait 900\n'),
    'mark-note-drag': dict(watch=[], before=tool(613) + 'click 800 600\nwait 500\ntype A note\nwait 200\nkey cmd-enter\nwait 900\nkey escape\nwait 300\n', do=pull(800, 600, (900, 560)) + 'wait 900\n'),
    'mark-note-open': dict(watch=[], before=tool(613) + 'click 800 600\nwait 500\ntype A note\nwait 200\nkey cmd-enter\nwait 900\nkey escape\nwait 300\n', do='click 800 600\nwait 900\n'),
    'mark-file': dict(watch=[], before=OPEN + f'pick {here}/v.png\nclick 910 76\nwait 300\nclick 945 143\nwait 700\n', do='move 700 600\nwait 200\nclick 700 600\nwait 900\n'),
    'mark-sign': dict(watch=['new'], before=OPEN + f'pick {here}/v.png\nclick 803 76\nwait 300\nclick 850 145\nwait 900\n', do='move 700 600\nwait 200\nclick 700 600\nwait 900\n' + pull(700, 600, (800, 560)) + 'wait 900\n'),
    'mark-text-drag': dict(watch=[], before=tool(645) + 'click 700 600\nwait 400\ntype Some words\nwait 300\nclick 1000 690\nwait 900\nclick 730 600\nwait 500\n', do=pull(730, 600, (850, 640)) + 'wait 900\n'),
    # forms
    'form-draw': dict(watch=[], before=FORM + 'click 543 76\nwait 200\n', do=pull(600, 560, (800, 590)) + 'wait 900\n'),
    'form-drag': dict(watch=[], before=FIELD, do=pull(700, 575, (760, 640)) + 'wait 900\n'),
    'form-size': dict(watch=[], before=FIELD, do=pull(800, 590, (900, 630)) + 'wait 900\n'),
    'form-fill': dict(watch=[], before=FIELD + 'click 1043 76\nwait 900\n', do='click 700 575\nwait 400\ntype Some answer\nwait 300\nclick 1040 690\nwait 900\n', late=False),
    # blacked out
    'black-drag': dict(watch=[], before=BLACK, do=pull(600, 560, (800, 600)) + 'wait 900\n'),
    'black-words': dict(watch=[], before=BLACK, do=pull(470, 452, (900, 452)) + 'wait 900\n'),
    # the pages beside it
    'pages-drag': dict(watch=[], before=PAGES, do=pull(390, 200, (390, 560), 700) + 'wait 1200\n'),
    # let go of with Esc
    'picture-drag-escape': pic('down 600 330\npull 820 600 400\nkey escape\nwait 200\nup 820 600\nwait 700\n'),
    'mark-drag-escape': dict(watch=['blue'], before=tool(742) + menu(780, 112) + pull(700, 560, (900, 680)) + 'wait 900\n', do='down 701 590\npull 760 570 400\nkey escape\nwait 200\nup 760 570\nwait 700\n'),
    # the page meanwhile
    'picture-drag-edge': dict(watch=['pic'], before=CONTENT + PIC, do='down 600 330\npull 700 790 500\nwait 900\nup 700 790\nwait 900\n'),
    'zoomed-picture-drag': dict(watch=['pic', 'blue'], drag='pic', before=CONTENT + 'pinch 600 350 0.6\nwait 900\nclick 600 350\nwait 900\n', do=pull(600, 350, (700, 450)) + 'wait 900\n'),
    'scroll-after-drag': pic(pull(600, 330, (700, 380)) + 'scroll 700 400 -300 400\nwait 300\nscroll 700 400 300 400\nwait 900\n', stray=False),
    'dark-picture-drag': pic(pull(600, 330, (820, 600)) + 'wait 900\n', dark=True),
}
