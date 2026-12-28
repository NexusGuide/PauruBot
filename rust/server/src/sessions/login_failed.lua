local factors = {1, 4, 10}
for i, key in ipairs(KEYS) do
    local counter = "rl:" .. key
    local count = redis.call("INCR", counter)
    if count == 1 then redis.call("EXPIRE", counter, ARGV[2]) end
    if count >= tonumber(ARGV[1]) * factors[i] then
        redis.call("SET", "loginlock:" .. key, "1", "EX", ARGV[2])
    end
end
return 1
