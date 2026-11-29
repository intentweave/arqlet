import sys,heapq
def passes(f):
    cur=[]
    for l in open(f):
        if l.startswith('P '):
            _,d,us,name=l.split(None,3); cur.append((int(d),int(us),name.strip()))
        elif l.startswith('ROOTEND'):
            yield cur; cur=[]
def build(rec):
    # post-order records; children have depth+1 and come before parent
    stack=[]  # list of (depth, node)
    for d,us,name in rec:
        node={'d':d,'inc':us,'name':name,'kids':[]}
        kids=[]
        while stack and stack[-1]['d']==d+1:
            kids.append(stack.pop())
        node['kids']=kids[::-1]
        stack.append(node)
    assert len(stack)==1
    return stack[0]
def span(node,p):
    kids=node['kids']
    ks=sum(k['inc'] for k in kids)
    self_=max(0,node['inc']-ks)
    if not kids: return node['inc']
    # list scheduling kids (in order) on p workers
    h=[0]*p
    for k in kids:
        s=span(k,p); i=h.index(min(h)); h[i]+=s
    return self_+max(h)
for f in sys.argv[1:]:
    ps=list(passes(f))
    tot=0
    for rec in ps:
        r=build(rec); tot+=r['inc']
    print(f, 'passes',len(ps),'place ms',tot/1000, end=' ')
    for p in (1,2,4,8):
        print('p%d: %.1f'%(p,sum(span(build(r),p) for r in ps)/1000),end=' ')
    print()
    # top-level breakdown of last pass
    r=build(ps[-1]); ks=r['kids']
    print('  root kids',len(ks),'root self ms',(r['inc']-sum(k['inc'] for k in ks))/1000, 'biggest kid ms',sorted((k['inc'] for k in ks),reverse=True)[:5])
