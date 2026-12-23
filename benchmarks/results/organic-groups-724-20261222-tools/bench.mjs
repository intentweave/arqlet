import {gen} from './gen.mjs';import {go} from './measure.mjs';
const opts={groupingPriority:[{by:'team'},{by:'parent'}]};
const rows=[];
for(const [n,k,m] of [[30,3,45],[60,5,90],[100,6,150],[200,8,300],[300,10,450]]){
  const g=gen(n,k,m);
  for(const [lab,st,o] of [['organic plain','organic',{}],['organic+groups','organic',opts],['layered+groups','',opts]]){
    // best of 3 for the import time
    let r;for(let i=0;i<3;i++){const x=go(g,st,o,lab);if(!r||x.importMs<r.importMs)r=x;}
    rows.push({nodes:n,edges:m+4,groups:k,...r});
  }
}
for(const r of rows)console.log(JSON.stringify(r));
