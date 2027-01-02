"""Checks every step that the real core took in the simulator against rules.py, the rules that prove.py proves.
../target/release/verify follow correct 1 60000 > steps.txt; python3 compare.py steps.txt. Or, for every step that is possible without power cuts: STEPS=1 verify closed calm > steps.txt. Exit code 0: every step is one of the rules.

The core may always ask more, note more old versions and remember fewer checkpoints than a rule says: that is proved too.
Not compared: damaged contents, folders that come back empty, and a list that is shortened."""
import sys,collections,rules
from rules import S,And,zero
F='file agreed point offer offered card ask past ch'.split()
def state(t):
    t=t.split()
    if t==['-']: return None
    d=dict(zip(F,map(int,t))); lost=d['ask']==2      # 2: only a lost version to name, no doubt about the file itself
    if d['point']==-1: d['agreed']=-1      # without a checkpoint nothing is agreed
    d.update(card=d['card']==1,ask=d['ask']==1,past=d['past']==1,ch=d['ch']==1,late=False,put=False,al=False,wk=False,dn=False); s=S(**d); s.d['lost']=lost; return s
def differs(b,r,skip=()):
    """What the core has (b) and the rule does not allow (r)."""
    out=[k for k in ('file','agreed','point') if b.d[k]!=r.d[k] and k not in skip]
    if r.card and not b.card: out.append('question lost')
    if b.card and not r.card: out.append('question more')
    if r.ask and not (b.ask or b.card): out.append('doubt lost')
    if r.past and not b.past and b.agreed<=0: out.append('old version not noted')
    if b.ch and not r.ch: out.append('knows a checkpoint too many')
    return out
def alone(a,b,boot):
    """Saves, deletions and power cuts between two commits."""
    out=differs(b,a,['file'])+(['offer'] if a.offer!=b.offer else [])
    if a.file==b.file: return out
    if boot<2: return out+([] if b.file or b.past or not rules.delete(a).past else ['deletion not noted'])
    if a.offered==-3: return out+([] if b.ask or b.card else ['no doubt'])      # a decision was sent about the file that was here
    c=rules.cut(a.w(offered=-1 if a.offered==-2 else a.offered),b.file); return out+([] if b.ask or b.card or not c.ask else ['no doubt'])+(['not noted'] if c.past and not b.past else [])
def check(line):
    head,a,b,o,e,q=[z.strip() for z in line.split('#')[0].split('|')]; kind,l,boot,said,_,shared=head.split(); boot=int(boot); a,b,o,e=map(state,(a,b,o,e)); q=int(q); n=b.point
    whole=said.endswith('+whole'); said=said.replace('+whole',''); word={'ask-forget':'forget','-':'same' if whole else 'nothing'}.get(said,said)
    if kind=='local': return kind,alone(a,b,boot)
    if kind.startswith('withdraw'): return kind,alone(rules.withdraw(a),b,boot)
    if kind=='forget': return kind,([] if rules.may_forget_list(a) else ['offer open'])+(['kept a checkpoint'] if b.ch else [])
    if kind=='offer':
        want={'put':a.file,'same':None,'nothing':-2}.get(word); return kind+' '+word,alone(a.w(offer=b.offer),b,boot)
    if word[:7]=='decided': word='keep x' if (word[-1]=='0')==(l=='1') else 'keep y'
    if kind=='answer':
        x=a.w(offered={'nothing':-1,'ask':-1,'forget':-1,'keep x':a.file,'keep y':a.file}.get(word,a.offered),late=boot==1)
        if a.lost and x.offered!=-1 and x.offered==o.agreed: x=x.w(ask=False)      # the version that was lost is agreed now, so it is not lost
        return kind+' '+word,([] if rules.may_answer(x,o) else ['not my offer'])+differs(b,rules.answer(x,o,q))
    # The sender decided from what the receiver said at the start; what was saved there since is a later step. Only a put looks at the file itself.
    y=a if word=='put' or boot or l=='0' or e is None else a.w(file=e.file,card=e.card,ask=e.ask); best=None
    # Before the program started again somebody may have saved or deleted the file: two steps that are rules too, in one commit.
    for y,w in [(y,w) for y in [y]+([rules.save(y,o.file),rules.delete(y)] if boot==1 and word=='put' else []) for w in [word]+(['new'] if word=='same' else [])]:
        for name,when,r in rules.receives(o,y,w,n,q):
            d=differs(b,r,['file'] if word!='put' or name!='landing' else ['file'])+([] if when and (w!='new' or shared=='1') else ['when'])
            if best is None or len(d)<len(best[1]): best=(name,d)
    return kind+(' after a power cut' if boot==2 else ' after a restart' if boot else '')+': '+best[0],best[1]
def main(f):
    good=collections.Counter(); bad=collections.defaultdict(list)
    for line in open(f):
        if ' | ' not in line: continue      # how many states there were
        k,d=check(line)
        if d: bad[k,', '.join(d)].append(line.strip())
        else: good[k]+=1
    if not good: sys.exit('no steps')
    print(f'{sum(good.values())} different steps are among the rules, {sum(map(len,bad.values()))} are not')
    if '-v' in sys.argv:
        for k,n in sorted(good.items()): print(f'{n:8} {k}')
    for k,v in sorted(bad.items(),key=lambda x:-len(x[1])): print(f'NOT A RULE {len(v):6} {k[0]}: {k[1]}\n        {min(v,key=len)}')
    return not bad
if __name__=='__main__': sys.exit(not main(sys.argv[1]))
