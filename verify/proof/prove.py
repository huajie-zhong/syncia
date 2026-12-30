"""Two induction proofs (Z3) about the rules in rules.py, for one file on two laptops and any number of steps.
1. A landing never replaces or removes a text, unless the new one was made from it, or a person deleted it, decided against it, or did so with something made from it.
2. A deleted file stays deleted: when a file is put where there is none, it does not stand for a text whose deletion is part of the receiver's history. It may if somebody made the file again, or a person decided for it.
A deletion whose note a power cut took before it was on disk counts as undone.

Every earlier state of a laptop stays possible for ever (a restored disk), so a step may take any state of each laptop, not only the last one. That also covers messages that arrive late.
python3 prove.py [rules to switch off, with commas]. Exit code 0: proved."""
import sys,time,rules
from z3 import *
from rules import S,calm,zero,SAID,on
I,B=IntSort(),BoolSort(); F=dict(file=I,agreed=I,point=I,offer=I,offered=I,card=B,ask=B,late=B,put=B,past=B,ch=B,al=B,wk=B,dn=B)
def state(n): return S(**{f:Const(f'{n}.{f}',t) for f,t in F.items()})
def z(s): return S(**{f:(v if is_expr(v) else IntVal(v) if F[f]==I else BoolVal(v)) for f,v in s.d.items()})
p,nxt,v=Ints('p nxt v'); isq=Bool('v is q')
def ite(c,x,y): x,y=z(x),z(y); return S(**{f:If(c,x.d[f],y.d[f]) for f in F})
def wf(s,n): return And(s.file>=0,s.agreed>=-1,s.point>=-1,s.point<n,s.offer>=-1,s.offer<n,Implies(s.offer!=-1,s.point<s.offer),s.offered>=-1,Implies(s.point==-1,s.agreed==-1),Implies(s.ch,And(p>=0,p<n,s.point!=-1)))
def steps(l):
    """name, when, new (now, on disk) of laptop l, of the other one, and what kind it is. Laptop l is the one that acts, or that receives."""
    A,O=(state('A'),state('As')),(state('B'),state('Bs')); a,saf=A; out=[]
    one=lambda n,g,new,**k: out.append((n,g,z(new[0]),z(new[1]),None,k))
    one('save',[v>0],(a.w(file=v,al=Or(isq,a.al)),saf),save=True)
    one('delete',[a.file!=0],(rules.delete(a),saf),delete=True)
    one('restore',[],(a,a)); d=rules.lost_records(a); one('records lost',[],(d,d))
    f=rules.forget_list(a); one('list forgotten',[a.point!=-1,rules.may_forget_list(a)],(f,f))
    for i in (0,1):
        for j in (0,1): c=after_cut(A,i,j); one(f'power cut, records {["now","on disk"][i]}, file {["now","on disk"][j]}',[],(c,c))
    w=rules.withdraw(a); one('offer withdrawn',[a.offer!=-1],(w,w))      # both happen at the start of a synchronization, right after a flush
    for n,g,c in (('ask more',True,dict(ask=True)),('note more',True,dict(past=True)),('no note while agreed',a.agreed>0,dict(past=False)),('fewer checkpoints',True,dict(ch=False))): one(n,[g],(a.w(**c),saf.w(**c)))
    b=O[0]; r=z(rules.answer(a,b,p)); one('answer',[rules.may_answer(a,b)],(r,r))      # the offered file is on disk; what was saved since is a step after this one
    r=z(rules.refused_late(b,a,p)); one('refused after a power cut',[rules.may_refuse_late(b,a)],(r,r))
    x,y=O[0],a
    for said in SAID:
        sent=z(rules.offers(x,said,nxt)); sentsafe=sent      # what is offered was flushed before
        for n,g,t in rules.receives(x,y,said,nxt,p):
            t=z(t); safe=t      # the batch is on disk before anything moves, so a cut leads to this state, to the one before, or to `refused_late`
            out.append((n,[g],t,safe,(sent,sentsafe),dict(said=said)))
    return A,O,out
def after_cut(L,i,j):
    """Records and file each as they are now (0) or as they were on disk (1)."""
    a,saf=L; x,f=L[i],L[j]; undone=And(a.past,Not(x.past)); c=rules.cut(x,f.file)
    return z(c.w(al=f.al,wk=f.wk,dn=If(undone,saf.dn,If(And(f.file==0,a.file==0),a.dn,f.dn))))
SHOW=[]
def unproved(hyp,goals,ms=20000):
    s=Solver(); s.set('timeout',ms); s.add(hyp); s.push(); s.add(Not(And(*[g for _,g in goals]))); r=s.check(); s.pop()
    if r==unsat: return []
    bad=[]
    for k,g in goals: s.push(); s.add(Not(g)); r=s.check(); bad+=[] if r==unsat else [k]; SHOW.append((k,s.model())) if r==sat else None; s.pop()
    return bad
def report(name,t0,kinds,possible,bad,n):
    print(f'{name}: {kinds} kinds of steps, {len(possible)} never possible, {n} claims, {time.time()-t0:.0f} s:','PROVED' if not bad else 'NOT proved')
    for k in possible: print('    never possible:',k)
    for k,x in bad.items(): print('   ',k,sorted(x))
    return not bad
# ---------------------------------------------------------------- 1. no text is lost silently
def first():
    anc=Function('anc',I,I,B); gone=Function('gone',I,B); a,b,c=Ints('a b c'); t0=time.time()
    AX=[ForAll([a],anc(a,a)),ForAll([a,b,c],Implies(And(anc(a,b),anc(b,c)),anc(a,c)),patterns=[MultiPattern(anc(a,b),anc(b,c))]),ForAll([a,b],Implies(And(gone(a),anc(a,b)),gone(b)),patterns=[MultiPattern(gone(a),anc(a,b))]),nxt>=1]
    made=lambda new,old: Or(new==old,gone(old),And(new>0,anc(new,old)))
    def alone(L,n):
        s,d=L; return [('form',And(wf(s,n),wf(d,n)))]+[(k,Implies(And(calm(s),g),made(s.file,t))) for k,g,t in [('made from agreed',s.agreed>0,s.agreed)]]+[('made from offered',Implies(And(s.offer!=-1,s.offered>0,Or(Not(s.ask),Not(s.late))),made(s.file,s.offered)))]+[('offer made from agreed',And(*[Implies(And(calm(t),t.offer!=-1,t.offered>0,t.agreed>0),made(t.offered,t.agreed)) for t in L])),('on disk',And(*[Implies(s.d[k]!=d.d[k],False) for k in 'agreed point offer offered card ask late put'.split()]))]
    def fits(s,t): return And(Implies(And(s.point!=-1,s.point==t.point),Or(s.agreed==t.agreed,s.card,t.card)),Implies(And(s.offer!=-1,s.offer==t.point),Or(And(t.card,t.agreed>0),t.agreed<=0,And(s.offered==-1,t.agreed==s.agreed),And(s.offered>=0,made(s.offered,t.agreed)))))
    Z=(state('Z'),state('Zs')); bad={}; never=[]; kinds=n=0
    for l in (0,):
        A,O,T=steps(l); old=[A,O,Z]; hyp=AX+[g for L in old for _,g in alone(L,nxt)]+[fits(s,t) for L in old for M in old for s in L for t in M]
        for name,guard,now,safe,sent,k in T:
            kinds+=1; h=hyp+guard; a,x=A[0],O[0]
            if 'save' in k: h=h+[anc(v,a.file)]
            if 'delete' in k: h=h+[gone(a.file)]
            if name=='decision, keep x': h=h+[gone(a.file)]
            if name=='decision, keep y': h=h+[gone(x.file)]
            s=Solver(); s.set('timeout',10000); s.add(h); never+=[name] if s.check()==unsat else []
            news=[(now,safe)]+([sent] if sent else []); goals=[(k,g) for L in news for k,g in alone(L,nxt+1)]
            goals+=[('fits',fits(s,t)) for L in news for M in old+news for s in L for t in M]+[('fits, others',fits(t,s)) for L in news for M in old for s in L for t in M]
            if name=='landing': goals.append(('THEOREM',Implies(a.file>0,made(x.file,a.file))))
            n+=len(goals); r=unproved(h,goals); 
            if r: bad.setdefault(name,set()).update(r)
    s0=[]
    for there in (0,1):
        s=z(S(file=there,agreed=there,point=0,offer=-1,offered=-1,card=False,ask=False,late=False,put=False,past=False,ch=p==0,al=False,wk=False,dn=False)); s0+=unproved(AX,[(k,g) for k,g in alone((s,s),1)]+[('fits',fits(s,s))])
    if s0: bad['start']=set(s0)
    return report('No text is lost silently',t0,kinds,never,bad,n)
# ---------------------------------------------------------------- 2. a deleted file stays deleted
class G:
    """About p and q. K, D, W: what stood for q (al), knew its deletion (dn), had it made again (wk) on each laptop when p was agreed. aft: q was made after p, by1: on laptop 1. Z: at p both agreed on "no file". R: p came with a question. U: p came with a batch of files. N: the receiver knew the deletion of q then, without a note."""
    def __init__(g,**k): g.__dict__.update(k)
def second():
    t0=time.time(); two=lambda n: (Bool(n+'0'),Bool(n+'1')); g0=G(K=two('K'),D=two('D'),W=two('W'),aft=Bool('aft'),by1=Bool('by1'),Z=Bool('Z'),R=Bool('R'),U=Bool('U'),N=Bool('N')); bad={}; never=[]; kinds=n=0
    own=lambda g,l: And(g.aft,g.by1 if l else Not(g.by1)); nobody=lambda g: And(Not(g.K[0]),Not(g.K[1]),Not(g.aft))      # q was there before p, and nobody stood for it at p
    def about(g,n): return [('p',And(Implies(g.aft,p<n),Implies(And(g.N,g.U),nobody(g)),Implies(g.R,Not(Or(*g.K))),Implies(Or(p>=n,g.aft),Not(Or(*g.K,*g.D,*g.W,g.N))),*[Not(And(g.K[i],Or(g.D[i],g.W[i]))) for i in (0,1)],Implies(g.Z,And(Not(And(*g.K)),Not(And(g.K[0],Or(g.D[1],g.W[1]))),Not(And(g.K[1],Or(g.D[0],g.W[0])))))))]
    def inv(g,s,l,n):
        at=lambda c: And(p>=0,c==p); knew=Or(g.K[l],g.D[l],g.W[l],own(g,l)); had=Or(g.K[l],own(g,l)); here=Or(at(s.offer),And(at(s.point),Not(s.card)))
        return [('form',And(wf(s,n),Implies(s.file==0,Not(Or(s.al,s.wk))),Not(And(Or(s.al,s.wk),s.dn)),Not(And(s.al,s.wk)),Implies(And(s.offer!=-1,s.put),And(s.agreed!=-1,Not(s.card))))),('nothing agreed is asked about',Implies(And(s.point!=-1,s.agreed==-1),s.card)),
            ('agreed at p',Implies(And(at(s.point),Not(s.card)),(s.agreed==0)==g.Z)),('knew at p',Implies(And(here,Or(s.al,s.wk,s.dn)),knew)),('asked at p',And(Implies(And(at(s.point),g.R),s.card),Implies(And(at(s.point),s.agreed==-1),g.R),Implies(And(at(s.point),s.card,Not(g.R)),g.U),Implies(at(s.offer),s.put==g.U),Implies(at(s.offer),And(Implies(And(s.card,s.offered==-1),g.R))))),('had at p',Implies(And(Or(at(s.point),And(at(s.offer),Not(g.R))),calm(s),s.al),had)),
            ('came back, so doubted',Implies(And(s.ch,s.al,nobody(g)),Not(calm(s)))),('not noted, so gone at p',Implies(And(s.ch,Not(s.past),s.agreed<=0,s.dn),nobody(g))),('not noted, so gone at the offer',Implies(And(at(s.offer),Not(s.past),s.agreed<=0,s.dn),nobody(g)))]
    def laptop(g,L,l,n):
        a,d=L; out=inv(g,a,l,n)+[('on disk',And(*[a.d[k]==d.d[k] for k in 'agreed point offer offered card ask late put ch'.split()],Implies(d.past,a.past),Implies(d.dn,a.dn),Implies(Or(d.al,d.wk),Or(a.al,a.wk,a.dn)),
            Implies(And(a.file==d.file,a.file>0),And(a.al==d.al,a.wk==d.wk,a.dn==d.dn)),Implies(d.file==0,Not(Or(d.al,d.wk))),Not(And(Or(d.al,d.wk),d.dn)),Not(And(d.al,d.wk)),d.file>=0))]
        return out+[(k+', after a cut',f) for i in (0,1) for j in (0,1) for k,f in inv(g,after_cut(L,i,j),l,n)]
    Z=(state('Z'),state('Zs'))
    for l in (0,1):
        A,O,T=steps(l); base=[f for _,f in about(g0,nxt)]+[f for L,m in ((A,l),(O,1-l)) for _,f in laptop(g0,L,m,nxt)]+[nxt>=1]+[Implies(And(s.point!=-1,s.point==t.point),Or(s.agreed==t.agreed,s.card,t.card)) for s in (*A,*O) for t in (*A,*O)]; a,x=A[0],O[0]; b=x
        for name,guard,now,safe,sent,k in T:
            kinds+=1; h=base+guard; g=g0; m=nxt; goals=[]
            if 'save' in k:      # every save is a new text
                all_=[*A,*O,*Z]; h=h+[Implies(isq,Not(Or(*[Or(s.al,s.wk,s.dn) for s in all_],*g0.K,*g0.D,*g0.W,g0.aft,g0.N)))]+[And(v!=s.file,v!=s.agreed,v!=s.offered) for s in all_]
                g=G(K=g0.K,D=g0.D,W=g0.W,aft=If(isq,p<nxt,g0.aft),by1=If(isq,BoolVal(l==1),g0.by1),Z=g0.Z,R=g0.R,U=g0.U,N=g0.N)
            if name=='refused after a power cut':      # y is what became of the laptop that received this very batch. A deletion that it knows without a note, it knew then: its own ones are noted, and the list is not forgotten in between
                h=h+[Implies(And(p==x.offer,a.dn,Not(a.past),a.agreed<=0),g0.N)]
                c=a.agreed!=-1; r2=unproved(h+[p==a.point],[('about the last checkpoint',c)]); n+=1; h=h+[c]
                if r2: bad.setdefault(name,set()).update(r2)
            if sent:
                m=nxt+1; new=p==nxt; o=z(rules.again(x)); r=[None,None]; q=now.card; r[l]=(And(now.al,calm(now)),And(Or(now.dn,a.dn),Not(now.al),Not(now.wk)),Or(now.wk,And(now.al,Not(calm(now))))); r[1-l]=(And(o.al,Not(q)),x.dn,Or(o.wk,And(o.al,q))); f=lambda i,old: tuple(If(new,r[j][i],old[j]) for j in (0,1))
                g=G(K=f(0,g0.K),D=f(1,g0.D),W=f(2,g0.W),aft=And(g0.aft,Not(new)),by1=g0.by1,Z=If(new,now.agreed==0,g0.Z),R=If(new,now.card,g0.R),U=If(new,k['said']=='put',g0.U),N=If(new,And(a.dn,Not(a.past),a.agreed<=0),g0.N))
                claim=lambda has,lacks: Implies(lacks.file==0,Not(And(has.al,lacks.dn)))
                if name in('landing','new there','new here'):
                    c=claim(a,x) if name=='new here' else claim(x,a); extra=[p==x.point] if name=='landing' else [x.ch,a.ch]      # any p will do for the claim: here one that both have
                    r2=unproved(h+extra,[('THEOREM',c)]); n+=1; h=h+[c]
                    if r2: bad.setdefault(name,set()).update(r2)
                if name not in('same','new there','new here','question, records do not fit'):      # the same for the checkpoint that they have in common
                    one=lambda s,t: Not(And(s.al,calm(s),Or(t.dn,t.wk,t.al))); c=Implies(And(x.agreed<=0,a.agreed<=0,Not(x.card),Not(a.card)),And(one(x,a),one(a,x))); r2=unproved(h+[p==x.point],[('at the last checkpoint',c)]); n+=1; h=h+[c]
                    if r2: bad.setdefault(name,set()).update(r2)
            s=Solver(); s.set('timeout',10000); s.add(h); never+=[name] if s.check()==unsat else []
            goals+=about(g,m)+laptop(g,(now,safe),l,m)+(laptop(g,sent,1-l,m) if sent else [])
            r=unproved(h,goals); n+=len(goals)
            for i in (0,1): q=[(k+' (others)',f) for k,f in laptop(g,Z,i,m)]; n+=len(q); r+=unproved(h+[f for _,f in laptop(g0,Z,i,nxt)],q)
            if r: bad.setdefault(name,set()).update(r)
    for there in (0,1):
        al=Bool('q0'); s=z(S(file=there,agreed=there,point=0,offer=-1,offered=-1,card=False,ask=False,late=False,put=False,past=False,ch=p==0,al=al,wk=False,dn=False)); no=BoolVal(False)
        g=G(K=(And(p==0,al),)*2,D=(no,no),W=(no,no),aft=g0.aft,by1=g0.by1,Z=If(p==0,there==0,g0.Z),R=no,U=no,N=no)
        for l in (0,1):
            r=unproved([Implies(al,there==1),Not(g.aft)],about(g,IntVal(1))+laptop(g,(s,s),l,IntVal(1)))
            if r: bad.setdefault('start',set()).update(r)
    return report('A deleted file stays deleted',t0,kinds,never,bad,n)
if __name__=='__main__':
    rules.OFF.update(x for x in (sys.argv[1] if len(sys.argv)>1 else '').split(',') if x); ok=first(); ok=second() and ok; sys.exit(not ok)
