import { useQuery } from "@tanstack/react-query";
import { code } from "./code";
import { useProject } from "./data";

export function useRepos() {
  const { path } = useProject();
  return useQuery({ queryKey: ["repos", path], queryFn: () => code.repos(path) });
}
