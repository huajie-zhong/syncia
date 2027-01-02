"""The rules of Syncia for one file and two laptops, one function per step of the core. `prove.py` proves them with Z3 for any
number of steps; `compare.py` applies the same functions to every step that the real core takes in the simulator.

A state is what one laptop has. Versions: 0 is no file, -1 is "none". past: the list of old versions has one of this file.
put: the open offer is a batch with files. late: the power went since the open offer was sent.
ch: a checkpoint p, any one, is in its chain. Only for the second theorem, about any one text q: al, it stands for q;
wk, q was made again after a doubt or a question; dn, the history of its file includes the deletion of q.

A synchronization is: x offers (`offers`), y receives (`receives`), x reads the answer (`answer`). x and y go on with
other steps in between, and an answer that is lost simply comes later or never."""
import z3
def _all(a): return all(isinstance(x,(bool,int)) for x in a)
def And(*a): return all(a) if _all(a) else z3.And(*a)
def Or(*a): return any(a) if _all(a) else z3.Or(*a)
def Not(a): return not a if _all([a]) else z3.Not(a)
def If(c,a,b): return (a if c else b) if _all([c]) else z3.If(c,a,b)
class S:
    def __init__(s,**k): s.d=k
    def __getattr__(s,k):
        if k=='d': raise AttributeError(k)
        return s.d[k]
    def w(s,**k): return S(**{**s.d,**k})
OFF=set()      # rules switched off, to see that the proof needs them
def on(r): return r not in OFF
def zero(a): return If(a==-1,0,a)
def changed(x): return x.file!=zero(x.agreed)
def calm(s): return And(Not(s.ask),Not(s.card))
def known(x,y): return And(x.point!=-1,x.point==y.point) if on('UseCheckpoint') else And(x.point!=-1,y.point!=-1)
def again(s): return s.w(al=And(s.al,calm(s)),wk=Or(s.wk,And(s.al,Not(calm(s)))))      # what was doubted or asked about counts as made again
# ---- one laptop alone
def save(a,v): return a.w(file=v)
def delete(a): return a.w(file=0,al=False,wk=False,dn=Or(a.dn,a.al,a.wk),past=Or(a.past,And(a.file>0,a.file!=a.agreed)) if on('NoteLocal') else a.past)
def lost_records(a): return a.w(late=False,put=False,agreed=-1,point=-1,offer=-1,offered=-1,card=False,ask=False,past=False,ch=False)
def forget_list(a): return a.w(past=False,ch=False)
def may_forget_list(a): return a.offer==-1 if on('PruneOpen') else True
def withdraw(a): return a.w(offer=-1,offered=-1,late=False,put=False)
def cut(x,file):
    """The power went: x is what the records say, `file` what is on the disk. Without records nothing can be compared, so a note is enough."""
    should=If(And(x.offer!=-1,x.offered!=-1),x.offered,zero(x.agreed)); odd=Or(file!=should,And(file==0,x.agreed>0)); bare=And(x.point==-1,x.offer==-1,file==0)
    return x.w(file=file,late=True,ask=Or(x.ask,And(odd,Not(bare))) if on('Doubt') else x.ask,past=Or(x.past,And(odd,bare)))
# ---- two laptops: x sent, y receives. n: the new checkpoint; p: the one that `ch` is about
SAID=['same','new','put','nothing','ask','forget','keep x','keep y']
def offers(x,said,n):
    return x.w(offer=n,late=False,put=said=='put',offered=0 if said=='new' else x.file if said in('same','put','keep x','keep y') else -1)
def passes(y,x,c,n,p):
    """y takes over what x remembers, and both agree on c."""
    told=Or(x.past,And(x.agreed>0,x.file!=x.agreed)) if on('Merge') else False
    return y.w(agreed=c,point=n,offer=-1,offered=-1,late=False,put=False,past=Or(y.past,told,And(y.agreed>0,y.agreed!=c)),ch=Or(And(y.ch,x.ch) if on('Merge') else y.ch,n==p))
def join(x,y):      # equal files
    dn=Or(x.dn,y.dn); al=Or(And(calm(x),x.al),And(calm(y),y.al)); any_=Or(x.al,y.al,x.wk,y.wk); f=y.file
    return dict(al=And(f!=0,al,Not(dn)),wk=And(f!=0,any_,Not(al),Not(dn)),dn=Or(dn,And(f==0,any_)))
def new_file(x,y): return And(x.file!=0,y.file==0,calm(x),calm(y),y.agreed<=0,Not(y.past))      # and a common checkpoint in both chains
def receives(x,y,said,n,p):
    """All that may come of it: name, when, and y afterwards."""
    none=lambda c: passes(y,x,c,n,p); out=[]
    same=('same',x.file==y.file,none(x.file).w(card=False,ask=False,**join(x,y)))
    if said=='same': out=[same]
    if said=='new': out=[('new there',new_file(x,y),none(0)),('new here',new_file(y,x),none(0))]
    if said=='nothing': out=[('nothing said',And(known(x,y),x.card==y.card),none(y.agreed))]
    if said=='ask': out=[('question',known(x,y),none(y.agreed).w(card=True,ask=False))]
    if said=='forget': out=[('question, records do not fit',True,none(-1).w(card=True,ask=False))]
    if said in('keep x','keep y'):
        out=[('decision, '+said,And(known(x,y),x.card,y.card),again(y).w(**{k:v for k,v in none(x.file if said=='keep y' else y.file).d.items() if k in('agreed','point','offer','offered','late','put','past','ch')},card=False,ask=False))]
    if said=='put':
        g=And(known(x,y),calm(x),changed(x)); base=y.file==zero(x.agreed) if on('UseBase') else True
        out=[('landing',And(g,base,calm(y),y.file==zero(y.agreed),x.file!=y.file),none(x.file).w(file=x.file,al=x.al,wk=x.wk,dn=x.dn)),
             ('landing, same file there',And(g,calm(y),x.file==y.file),same[2]),('landing, file in use',And(g,base,calm(y),y.file==zero(y.agreed)),none(y.agreed)),
             # After a power cut: another file of the batch had been in use, so this one was doubted until all of it could be recorded.
             ('landing, doubted before',And(g,y.ask,Not(y.card),zero(y.agreed)==zero(x.agreed),Or(y.file==0,y.file==zero(y.agreed))),none(x.file).w(file=x.file,ask=True,al=x.al,wk=x.wk,dn=x.dn)),
             ('same file there, doubted before',And(g,y.ask,Not(y.card),x.file==y.file),same[2].w(ask=True)),
             ('left out, doubted before',And(g,y.ask,Not(y.card)),none(y.agreed).w(ask=True)),
             ('landing, refused',g,none(y.agreed).w(card=True))]
    return out
def refused_late(x,y,p):
    """y had received the offer and even answered, then the power took that, and somebody saved before y started again. The batch is on its disk, so it records the same checkpoint once more, with a question."""
    return passes(y,x,y.agreed,x.offer,p).w(card=True)
def may_refuse_late(x,y): return And(x.offer!=-1,known(x,y),x.put,Not(y.card))      # with a question open here it had been refused at once
def answer(x,y,p):
    """x reads what became of its offer. y: the other laptop, right after it received it. A question about the offered version is over; a doubt since then is not."""
    over=x.offered!=-1; odd=And(x.ask,x.late,x.offered!=x.file)
    s=ghosts(x,over); agreed=If(And(y.card,y.agreed!=-1),x.agreed,y.agreed); return s.w(agreed=agreed,point=x.offer,offer=-1,offered=-1,late=False,put=False,card=Or(And(x.card,Not(over)),y.card),ask=Or(And(x.ask,Not(over)),odd),
        past=Or(x.past,y.past if on('Merge') else False,And(x.agreed>0,x.agreed!=agreed)),ch=Or(And(x.ch,y.ch) if on('Merge') else x.ch,x.offer==p))
def ghosts(x,over): return x.w(al=And(x.al,Or(calm(x),Not(over))),wk=Or(x.wk,And(x.al,Not(calm(x)),over)))
def may_answer(x,y): return And(x.offer!=-1,x.offer==y.point)
