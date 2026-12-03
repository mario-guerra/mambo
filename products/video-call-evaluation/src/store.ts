import "server-only";
import { usageSchema, estimateCost } from "./contracts";
type Entry={ created:number; seen:Set<string>; lastSequence:number; totals:Record<string,number>; costAvailable:boolean };
const sessions=new Map<string,Entry>();
export function createSession(){ const id=crypto.randomUUID(); sessions.set(id,{created:Date.now(),seen:new Set(),lastSequence:-1,totals:{},costAvailable:true}); return id; }
export function applyUsage(id:string, raw:unknown){ const entry=sessions.get(id); if(!entry) throw new Error("Unknown session"); const event=usageSchema.parse(raw); if(entry.seen.has(event.eventId) || event.sequence <= entry.lastSequence) return {accepted:false,cost:null}; entry.seen.add(event.eventId); entry.lastSequence=event.sequence; if(event.cumulative){ for(const [key,value] of Object.entries(event.dimensions)){ if(value < (entry.totals[key] ?? 0)){entry.costAvailable=false; return {accepted:false,cost:null};} entry.totals[key]=value; } } else for(const [key,value] of Object.entries(event.dimensions)) entry.totals[key]=(entry.totals[key]??0)+value; const cost=entry.costAvailable ? estimateCost(entry.totals) : null; return {accepted:true,cost}; }
export const sessionExists=(id:string)=>sessions.has(id);
