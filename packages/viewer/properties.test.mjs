import {test} from 'node:test';
import assert from 'node:assert/strict';
import {renderSvg} from './svg.js';
import {toReactFlow} from './react-flow.js';

class Element {
  constructor(tag) { this.tag=tag;this.children=[];this.attrs={};this.textContent=''; }
  append(...items) {this.children.push(...items);}
  replaceChildren(...items) {this.children=items;}
  setAttribute(k,v) {this.attrs[k]=v;}
  find(tag) {return this.children.flatMap(c=>[...(c.tag===tag?[c]:[]),...c.find(tag)]);}
}
const document={createElementNS:(_,tag)=>new Element(tag)};
function scene(node={}) {
  return {schemaVersion:1,bounds:{x:0,y:0,width:160,height:130},nodes:[{id:'a',kind:'service',label:'Alpha',bounds:{x:10,y:10,width:100,height:90},container:false,collapsed:false,invalid:false,...node}],routes:[],ports:[],labels:[],crossings:[],showPorts:false};
}
function draw(input,options={}) {const root=new Element('svg');renderSvg(root,input,{document,...options});return root;}

test('properties are opt-in, clipped inside the box, truncated, and keep the full text as a title',()=>{
  const lines=[{key:'owner',text:'owner: <script> a very long owner name & team'},{key:'status',text:'status: ok'}];
  const input=scene({propertyLines:lines});const before=JSON.stringify(input);const root=draw(input);
  assert.equal(JSON.stringify(input),before,'rendering does not modify the scene or its bounds');
  const group=root.find('g').find(x=>x.attrs.class==='lw-properties');assert.ok(group);
  assert.match(group.attrs['clip-path'],/^url\(#lw-arrow-\d+-properties-1\)$/);
  assert.equal(root.find('clipPath').length,1);
  const text=group.find('text');assert.equal(text.length,2);assert.ok(text[0].textContent.endsWith('…'));
  assert.equal(text[0].find('title')[0].textContent,lines[0].text,'full text is a text node, never markup');
  assert.equal(text[1].attrs.y,72,'property lines are spaced 16 units apart');
  assert.equal(draw(scene()).find('clipPath').length,0,'no property markup by default');
});

test('inside text cannot spill below a small box and its full value remains discoverable',()=>{
  const root=draw(scene({bounds:{x:10,y:10,width:60,height:40},propertyLines:[{key:'owner',text:'owner: Ada'}]}));
  const group=root.find('g').find(x=>x.attrs.class==='lw-properties');assert.equal(group.find('text').length,0);
  assert.ok(root.find('title').some(x=>x.textContent==='owner: Ada'));
});

test('circle properties clip to the actual disc, with the label above the property lines',()=>{
  const root=draw(scene({shape:'circle',propertyLines:[{key:'owner',text:'owner: Ada'}]}));
  const clip=root.find('clipPath')[0].find('circle')[0];assert.deepEqual([clip.attrs.cx,clip.attrs.cy,clip.attrs.r],[60,55,43]);
  const label=root.find('text').find(x=>x.textContent==='Alpha');assert.equal(label.attrs.y,48);
});

test('properties use the chosen text theme and prevent glyph styles from moving their content outside the box',()=>{
  const input=scene({propertyLines:[{key:'owner',text:'Ada'}]});
  const style={theme:{text:'#123456',row:'#123456'},rules:[{selector:'leaf',style:{glyph:'dot'}}]};
  const root=draw(input,{style});assert.equal(root.find('text').find(t=>t.attrs['data-property-key']==='owner').attrs.fill,'#123456');
  const mapped=toReactFlow(input,{style});assert.deepEqual(mapped.nodes[0].data.propertyLines,input.nodes[0].propertyLines);
  assert.equal(mapped.nodes[0].data.look.glyph,undefined,'the node retains its full-size content area');
  assert.deepEqual(mapped.nodes[0].style,{width:100,height:90});
});

test('actual engine rows take precedence and React Flow carries their geometry unchanged',()=>{
  const rows=[{id:'title',label:'Alpha',bounds:{x:14,y:14,width:92,height:24}},{id:'arqlet:property:owner',label:'owner: Ada',bounds:{x:14,y:40,width:92,height:22}}];
  const input=scene({rows,propertyLines:[{key:'owner',text:'should not duplicate'}]});
  assert.equal(draw(input).find('g').filter(g=>g.attrs.class==='lw-properties').length,0);
  assert.deepEqual(toReactFlow(input).nodes[0].data.rows,rows);
  const row=draw(input).find('text').find(t=>t.textContent==='owner: Ada');assert.equal(row.find('title')[0].textContent,'owner: Ada');
});

test('property clip ids are safe for arbitrary node ids and distinct across viewer hosts',()=>{
  const input=scene({id:'\"><script>',propertyLines:[{key:'owner',text:'Ada'}]});
  const a=draw(input),b=draw(input);
  assert.notEqual(a.find('clipPath')[0].attrs.id,b.find('clipPath')[0].attrs.id);
  assert.ok(!a.find('clipPath')[0].attrs.id.includes(input.nodes[0].id));
});

test('a default-height node shows one property line without resizing',()=>{
 const root=draw(scene({bounds:{x:10,y:10,width:180,height:54},propertyLines:[{key:'owner',text:'owner: Ada'},{key:'status',text:'status: ok'}]}));
 const text=root.find('text').filter(t=>t.attrs['data-property-key']);
 assert.equal(text.length,1);assert.equal(text[0].textContent,'owner: Ada');
});

test('grow text uses host-measured width rather than a character-count estimate',()=>{
 const text='iiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiii';
 const root=draw(scene({propertyMode:'grow',propertyLines:[{key:'thin',text}]}));
 assert.equal(root.find('text').find(t=>t.attrs['data-property-key']==='thin').textContent,text);
});

test('an edge style with count: none leaves out the count text of a weighted route',()=>{
  const input=scene();
  input.nodes.push({...input.nodes[0],id:'b',bounds:{x:10,y:200,width:100,height:50}});
  input.routes=[{id:'e',source:'a',target:'b',weight:5,points:[{x:60,y:100},{x:60,y:200}]}];
  const texts=root=>root.find('text').map(t=>t.textContent);
  assert.ok(texts(draw(input)).includes('5'));
  assert.ok(!texts(draw(input,{style:{rules:[{selector:'edge',style:{count:'none'}}]}})).includes('5'));
});
