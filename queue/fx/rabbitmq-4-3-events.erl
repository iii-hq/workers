%% What happens in the broker while the worker runs. A call that the worker makes says when, and no clock.
V = <<"/">>,
{ok, C} = amqp_connection:start({amqp_params_direct, none, none, V, node(), none, []}),
{ok, Ch} = amqp_connection:open_channel(C),
Dlq = fun(Name) -> <<"iii.__fn_queue::", Name/binary, "::dlq.queue">> end,
%% The one active consumer of these queues is this one.
amqp_channel:call(Ch, {'basic.qos', 0, 1, false}),
[amqp_channel:subscribe(Ch, {'basic.consume', 0, Dlq(Name), Name, false, false, false, false, []}, spawn(fun() -> timer:sleep(infinity) end))
 || Name <- [<<"fxsingle">>, <<"fxgoes">>]],
Out = fun(Name) ->
    {ok, Q} = rabbit_amqqueue:lookup(rabbit_misc:r(V, queue, Dlq(Name))),
    case amqqueue:get_type(Q) of
        rabbit_quorum_queue -> {ok, {_, N}, _} = ra:leader_query(amqqueue:get_pid(Q), {rabbit_fifo, query_messages_checked_out, []}), N;
        _ -> [{_, N}] = rabbit_amqqueue:info(Q, [messages_unacknowledged]), N
    end
end,
Until = fun(Is) -> (fun Again() -> case Is() of true -> ok; _ -> timer:sleep(1), Again() end end)() end,
Wait = fun(For) -> receive For -> ok end end,
%% The worker has two connections, and gets no third one until the broker refused it.
rabbit_vhost_limit:set(V, [{<<"max-connections">>, 3}], <<"fx">>),
Limit = spawn(fun() -> Wait(refused), rabbit_vhost_limit:clear(V, <<"fx">>) end),
%% Low on memory from the end of the first look at `fxlow` until a client counts `fxq`, or for 30 seconds.
Low = spawn(fun() ->
    Wait({looks, Dlq(<<"fxlow">>)}), Wait({counts, Dlq(<<"fxlow">>)}), Until(fun() -> Out(<<"fxlow">>) =:= 0 end),
    vm_memory_monitor:set_vm_memory_high_watermark({absolute, 1000}),
    (fun Old() -> receive {counts, _} -> Old() after 0 -> ok end end)(),
    Count = {counts, Dlq(<<"fxq">>)}, receive Count -> ok after 30000 -> ok end, timer:sleep(200), vm_memory_monitor:set_vm_memory_high_watermark(0.6)
end),
%% A queue stops and starts again as a look begins to wait for its first message. The end of the consumer
%% goes to the worker right behind the answer that there is one: the worker cannot do anything between them.
Goes = Dlq(<<"fxgoes">>),
spawn(fun() ->
    process_flag(priority, high),
    [erlang:trace_pattern(Function, [{'_', [], [{return_trace}]}], [])
     || Function <- [{rabbit_queue_type, consume, 3}, {rabbit_amqqueue, stat, 1}, {rabbit_vhost_limit, is_over_connection_limit, 1}]],
    erlang:trace(all, true, [call]),
    (fun Again(Looks, Went) -> receive
        {trace, Channel, call, {_, consume, [Q | _]}} ->
            {resource, _, _, Name} = amqqueue:get_name(Q), Low ! {looks, Name}, Again(Looks#{Channel => Q}, Went);
        {trace, Channel, return_from, {_, consume, _}, _} ->
            #{Channel := Q} = Looks, Now = not Went andalso amqqueue:get_name(Q) =:= rabbit_misc:r(V, queue, Goes),
            Now andalso exit(amqqueue:get_pid(Q), kill), Again(maps:remove(Channel, Looks), Went orelse Now);
        {trace, _, call, {_, stat, [Q]}} ->
            {resource, _, _, Name} = amqqueue:get_name(Q), Low ! {counts, Name}, Again(Looks, Went);
        {trace, _, return_from, {_, is_over_connection_limit, _}, {true, _}} -> Limit ! refused, Again(Looks, Went);
        _ -> Again(Looks, Went)
    end end)(#{}, false)
end),
ok.
