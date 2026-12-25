// Starting points of the try-it page (#986). Synthetic, written for this page: no data of anyone, nothing copied.
// Each is Mermaid flowchart text in the subset packages/mermaid reads. `strategy` is the layout the example is meant for. Provisional.
// The starting text of the Cypher tab (#988): CREATE patterns as a graph literal.
export const CYPHER_EXAMPLE = `CREATE (web:Service {id: "web", name: "Web app"})-[:CALLS {label: "sync"}]->(api:Service {id: "api", name: "API"}),
       (api)-[:CALLS {label: "queue"}]->(jobs:Service {id: "jobs", name: "Job runner"}),
       (jobs)-[:CALLS]->(store:Database {id: "store", name: "Store"}),
       (api)-[:CALLS]->(store),
       (back:Group {id: "back", name: "Backend"})-[:CONTAINS]->(api),
       (back)-[:CONTAINS]->(jobs),
       (back)-[:CONTAINS]->(store)
`;

export const EXAMPLES = [
  {
    id: 'pipeline', title: 'A build pipeline', strategy: 'layered',
    text: `flowchart LR
  %% A small pipeline with a retry loop.
  src[Source] --> lint{Lint passes?}
  lint -->|yes| build[Build]
  lint -->|no| fix([Fix the code])
  fix --> src
  build --> test[Run tests]
  test -- failures --> fix
  test ==> pack[Package]
  pack -.-> notes[Release notes]
  pack --> publish((Publish))
`,
  },
  {
    id: 'services', title: 'Services in two zones', strategy: 'layered',
    text: `flowchart TB
  user[Visitor] --> edge[Gateway]
  subgraph front [Front zone]
    direction LR
    edge --> web[Web app]
    web --> cache[(Cache)]
  end
  subgraph back [Back zone]
    api[API] & jobs[Job runner] --> store[(Store)]
    subgraph audit [Audit]
      log[Log writer]
    end
    api --> log
  end
  web --> api
  jobs -.-> web
`,
  },
  {
    id: 'loops', title: 'Cycles, self-loops, parallel edges', strategy: 'layered',
    text: `flowchart LR
  A[Idle] --> B[Working]
  B --> C[Review]
  C --> A
  C -->|rework| B
  B --> B
  A --> B
  C --- D[Archive]
`,
  },
  {
    id: 'network', title: 'A small mesh (organic)', strategy: 'organic',
    text: `flowchart TB
  n1((n1)) --- n2((n2)) --- n3((n3)) --- n1
  n3 --- n4((n4)) --- n5((n5)) --- n6((n6)) --- n4
  n2 --- n7((n7)) --- n8((n8))
  n8 --- n9((n9)) --- n7
  n5 --- n9
`,
  },
  {
    id: 'lines', title: 'Three lines and an interchange (octilinear)', strategy: 'octilinear',
    text: `flowchart LR
  hub[Central] --- a1[North 1] --- a2[North 2] --- a3[North 3]
  hub --- b1[East 1] --- b2[East 2] --- b3[East 3]
  hub --- c1[South 1] --- c2[South 2]
  b2 --- c2
`,
  },
];
