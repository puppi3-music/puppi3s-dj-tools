"""Feed every command in docs/GUIDE.html (<code>/<pre>), or in a Markdown file given as argument (`code`, ``` blocks),
through the real CLI parser (the binary's, DJTA_PARSE_ONLY=1: cli_spec.py); print the ones it rejects.
Placeholders (X, a|b|c, shell pipes) show up as false rejections: read the reason. Run from track-analyzer/, with the
binary built: python3 .claude/skills/update-docs/scripts/guide_commands.py [README.md]"""
import re,html,shlex,sys
from cli_spec import rejected, spec
path=sys.argv[1] if len(sys.argv)>1 else 'docs/GUIDE.html'
g=open(path).read()
if path.endswith('.md'):  # fenced blocks first, then inline code (table pipes escaped as \|)
  snips=re.findall(r'```[a-z]*\n(.*?)```',g,re.S); g=re.sub(r'```.*?```','',g,flags=re.S)
  snips+=[c.replace('\\|','|') for c in re.findall(r'`([^`\n]+)`',g)]
  snips=[html.escape(x) for x in snips]
else: snips=re.findall(r'<(?:code|pre)>(.*?)</(?:code|pre)>',g,re.S)
cmds={c.split()[0] for c in spec()}
bad=0
for s in snips:
  for line in html.unescape(re.sub('<[^>]+>','',s)).splitlines():
    line=re.sub(r'^.*?dj-track-analyzer\s+','',line.strip())
    if not line or line.split()[0] not in cmds or '--' not in line and len(line.split())<2: continue
    line=re.sub(r'<[^>]*>','X',line).replace('…','X').split(' #')[0]
    try: toks=shlex.split(line)
    except ValueError: continue
    why=rejected(toks)  # the binary routes `clips describe` itself
    if why: bad+=1; print('BAD:',line,'|',why[:120])
print('rejected',bad)
