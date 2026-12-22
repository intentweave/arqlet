// deterministic grouped graph: n nodes, k groups, edges ~ m, some in two groups, cycles, parallel, self-loops
export function gen(n,k,m,seed=1){
  let x=seed>>>0;const rnd=()=>{x=(Math.imul(x,1664525)+1013904223)>>>0;return x/4294967296;};
  const nodes=[...Array(n)].map((_,i)=>({id:`n${i}`,kind:'person',label:`n${i}`}));
  const edges=[];
  for(let i=0;i<m;i++){const a=Math.floor(rnd()*n);let b=rnd()<0.7?Math.min(n-1,Math.max(0,a+Math.floor(rnd()*7)-3)):Math.floor(rnd()*n);edges.push({id:`e${i}`,kind:'knows',source:`n${a}`,target:`n${b}`});}
  edges.push({id:'par1',kind:'knows',source:'n0',target:'n1'},{id:'par2',kind:'knows',source:'n0',target:'n1'},{id:'self',kind:'knows',source:'n2',target:'n2'},{id:'c1',kind:'knows',source:'n1',target:'n0'});
  const groups=[...Array(k)].map((_,g)=>({id:`g${g}`,label:`Group ${g}`,members:[]}));
  nodes.forEach((nd,i)=>{const g=Math.floor(i*k/n);groups[g].members.push(nd.id);if(i%11===0)groups[(g+1)%k].members.push(nd.id);});
  return {nodes,edges,defaultDirection:'lr',memberships:{dimensions:[{id:'team',label:'Team',groups}]}};
}
