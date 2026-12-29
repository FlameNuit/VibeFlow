# Bases vectorielles externes

Un Document Store garde ses vecteurs dans la base de VibeFlow (« Local Vector Store ») ou dans l'une de ces bases. Le choix se fait à l'étape
« Vector Store » de sa configuration ; « Test connection » vérifie l'adresse et la clé sans rien écrire.

| Base | Ce que VibeFlow crée | À préparer |
|---|---|---|
| Astra | la collection | une base Astra DB avec les vecteurs |
| Chroma, Elasticsearch, Milvus, OpenSearch, Qdrant, Weaviate | la collection ou l'index | rien |
| Couchbase (7.6.4 ou plus) | l'index de recherche | bucket, scope et collection ; services Data, Query et Search. La recherche par vecteurs de Couchbase n'existe pas sous Windows |
| Meilisearch (1.13 ou plus) | l'index | les deux clés : recherche et administration |
| MongoDB Atlas, ou MongoDB 8.2 avec `mongot` | la collection et l'index | l'adresse avec son utilisateur, et l'accès réseau de VibeFlow |
| Pinecone, Upstash Vector | rien | un index de la taille des vecteurs du modèle, en cosinus |
| Postgres | la table | l'extension pgvector |
| Redis 8, ou Redis Stack | l'index | rien |
| SingleStore | la table | la Data API ouverte (port 443, ou 9000 sur un serveur local) |
| Supabase | rien | la table et sa fonction, voir ci-dessous |
| Vectara | rien | un corpus. Vectara calcule ses propres vecteurs : ceux du modèle d'embedding ne servent pas |

Une collection remplie par un autre outil ne peut pas être interrogée : VibeFlow garde la liste de ce qu'il a écrit (VF-ADR-24).

## Supabase

Dans l'éditeur SQL du projet, en remplaçant `1536` par la taille des vecteurs du modèle d'embedding :

```sql
create extension if not exists vector;

create table documents (
  id uuid primary key,
  content text,
  metadata jsonb,
  embedding vector(1536)
);

create index on documents using gin (metadata jsonb_path_ops);

create function match_documents (query_embedding vector(1536), match_count int, filter jsonb default '{}')
returns table (id uuid, content text, metadata jsonb, similarity float)
language sql stable
as $$
  select d.id, d.content, d.metadata, 1 - (d.embedding <=> query_embedding)
  from documents d
  where d.metadata @> filter
  order by d.embedding <=> query_embedding
  limit match_count;
$$;

alter table documents enable row level security;
```

La clé du credential doit pouvoir écrire dans la table : avec la dernière ligne, seule la clé secrète (« service role ») le peut.

## Filtres

Chaque filtre s'écrit dans le langage de sa base et s'ajoute à celui de VibeFlow, qui ne rend que les chunks du Document Store.

| Base | Exemple |
|---|---|
| Couchbase | `{"match": "guide.md", "field": "metadata.source"}` |
| Meilisearch | `metadata.source = 'guide.md'` |
| MongoDB Atlas | `{"source": "guide.md"}` ; le champ doit être de type `filter` dans l'index |
| Supabase | `{"source": "guide.md"}` |
| Upstash | `source = 'guide.md'` |
| Vectara | `doc.source = 'guide.md'` ; le champ doit être un attribut de filtre du corpus |

## Mots et sens

Meilisearch (« Semantic Ratio ») et Vectara (« Lambda ») cherchent aussi par les mots. Les autres bases ne cherchent que par le sens : le pipeline
« Hybrid RAG & Graph » ajoute la recherche par les mots pour toutes.
