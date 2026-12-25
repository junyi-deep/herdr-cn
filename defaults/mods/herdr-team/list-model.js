// Each new host response is an immutable array. Cache only its last filter,
// so a long typing session does not keep every intermediate result alive.
function filterBy(matches) {
  const cache=new WeakMap();
  return (items,query)=>{
    if (!query) return items;
    const previous=cache.get(items);
    if (previous?.query===query) return previous.results;
    const results=items.filter(item=>matches(item,query));
    cache.set(items,{query,results});
    return results;
  };
}

export const searchItems=filterBy((item,query)=>item.search.includes(query));

const contains=(value,query)=>value?.toLowerCase().includes(query);
export const searchCrews=filterBy((crew,query)=>contains(crew.name,query) || crew.members.some(m=>
  contains(m.id,query) || contains(m.display_name,query) || contains(m.role,query) || contains(m.agent,query)));

// These rows have independent buttons. GPUI's virtual list only permits
// one action per row, so bound the native controls with a page window.
export const pageSize=24;
export const increments={up:-1,down:1,pageup:-pageSize,pagedown:pageSize};
export function pageWindow(count,cursor,size=pageSize) {
  const index=Math.max(0,Math.min(cursor,count-1));
  const start=index-index%size;
  return {index,start,end:Math.min(count,start+size),count,size};
}
