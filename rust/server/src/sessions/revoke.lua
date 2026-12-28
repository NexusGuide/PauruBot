-- Only delete the owner-checked values read by Rust. Redis Lua numbers
-- cannot represent all 64-bit staff IDs, so never compare decoded IDs here.
if redis.call("GET", KEYS[1]) ~= ARGV[1] then return -1 end
local removed = 0
for i = 3, #KEYS do
    local actual = redis.call("GET", KEYS[i])
    if not actual then
        redis.call("SREM", KEYS[2], KEYS[i])
    elseif ARGV[i-1] ~= "" and actual == ARGV[i-1] then
        removed = removed + redis.call("DEL", KEYS[i])
        redis.call("SREM", KEYS[2], KEYS[i])
    end
end
return removed
